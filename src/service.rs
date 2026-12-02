use crate::{
    config::{self, Config, Key, Result},
    device::{self, Device, Press},
    face,
    theme::Theme,
    watch::{Watches, file_targets},
};
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    process::{Pid, PidfdFlags, pidfd_open},
};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::fs::MetadataExt;
use std::{
    fs::{self, File, OpenOptions},
    io,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

pub fn status() -> String {
    let dir = config::runtime();
    let Ok(lock) = File::open(dir.join("service.lock")) else {
        return "Service offline".into();
    };
    match lock.try_lock_shared() {
        Ok(()) => "Service offline".into(),
        Err(fs::TryLockError::WouldBlock) => {
            fs::read_to_string(dir.join("status")).unwrap_or_else(|_| "Service starting".into())
        }
        Err(err) => format!("Service status unavailable · {err}"),
    }
}
struct Status {
    path: PathBuf,
    last: String,
}
impl Status {
    fn set(&mut self, value: String) {
        if value != self.last {
            eprintln!("{value}");
            if let Err(err) = config::atomic_write(&self.path, value.as_bytes()) {
                eprintln!("Service status: {err}");
            }
            self.last = value;
        }
    }
}

fn launch(key: &Key) -> io::Result<Option<Child>> {
    if key.command.trim().is_empty() {
        return Ok(None);
    }
    Command::new("/bin/sh")
        .args(["-c", &key.command])
        .stdin(Stdio::null())
        .spawn()
        .map(Some)
}

struct Session {
    config: Config,
    theme: Theme,
    page: usize,
    jobs: Vec<(Child, Option<OwnedFd>)>,
}
impl Session {
    fn reap(&mut self) {
        self.jobs.retain_mut(|(child, _)| match child.try_wait() {
            Ok(None) => true,
            Ok(Some(exit)) => {
                if !exit.success() {
                    eprintln!("Key action exited with {exit}");
                }
                false
            }
            Err(e) => {
                eprintln!("Key action: {e}");
                false
            }
        });
    }
    fn press(&mut self, press: Press) -> bool {
        match press {
            Press::Page(delta) => {
                self.page =
                    (self.page as i32 + delta).rem_euclid(self.config.pages.len() as i32) as usize;
                true
            }
            Press::Key(i) => {
                match launch(&self.config.pages[self.page].keys[i]) {
                    Ok(Some(child)) => {
                        let fd = pidfd_open(Pid::from_child(&child), PidfdFlags::empty()).ok();
                        self.jobs.push((child, fd));
                    }
                    Err(e) => eprintln!("Key {}: {e}", i + 1),
                    _ => {}
                }
                false
            }
        }
    }
    // Return true when files need reconciling or the retry deadline expires.
    // POLLIN/HUP/ERR on the HID descriptor is handled by the next device read.
    fn wait(
        &mut self,
        hid: Option<BorrowedFd<'_>>,
        watches: &Watches,
        deadline: Option<Instant>,
    ) -> Result<bool> {
        loop {
            self.reap();
            let now = Instant::now();
            if deadline.is_some_and(|d| d <= now) {
                return Ok(true);
            }
            let mut timeout = deadline.map(|d| d.saturating_duration_since(now));
            let mut fds = Vec::with_capacity(2 + self.jobs.len());
            let hid_index = hid.map(|fd| {
                fds.push(PollFd::from_borrowed_fd(fd, PollFlags::IN));
                fds.len() - 1
            });
            let watch_index = watches.fd.as_ref().map(|fd| {
                fds.push(PollFd::new(fd, PollFlags::IN));
                fds.len() - 1
            });
            for (_, fd) in &self.jobs {
                if let Some(fd) = fd {
                    fds.push(PollFd::new(fd, PollFlags::IN));
                } else {
                    // Kernels or sandboxes without pidfd_open still reap child processes.
                    let reap = Duration::from_secs(1);
                    timeout = Some(timeout.unwrap_or(reap).min(reap));
                }
            }
            let timeout = timeout.map(Timespec::try_from).transpose()?;
            match poll(&mut fds, timeout.as_ref()) {
                Ok(_) => {}
                Err(rustix::io::Errno::INTR) => continue,
                Err(e) => return Err(e.into()),
            }
            if watch_index.is_some_and(|i| !fds[i].revents().is_empty()) && watches.changed()? {
                return Ok(true);
            }
            if hid_index.is_some_and(|i| !fds[i].revents().is_empty()) {
                return Ok(false);
            }
        }
    }

    fn connected(
        &mut self,
        dev: &mut Device<impl io::Read + io::Write + AsFd>,
        state: &mut Status,
        path: &Path,
    ) -> Result<()> {
        let font = face::font()?;
        let mut watches = Watches::default();
        let mut sources: [Option<FaceSource>; 9] = Default::default();
        let mut last_faces: [Vec<u8>; 9] = Default::default();
        let mut refresh = true;
        let mut config_error = String::new();
        let mut repaint = true;
        let mut deadline = None;
        loop {
            if refresh {
                // Arm the watches before reading so an atomic save during reloading is queued.
                self.watch_files(&mut watches, path);
                match config::load(path) {
                    Ok(next) => {
                        self.config = next;
                        self.page = self.page.min(self.config.pages.len() - 1);
                        config_error.clear();
                    }
                    Err(e) => config_error = format!(" · Config error: {e}"),
                }
                let next = Theme::load();
                if next != self.theme {
                    sources = Default::default();
                    self.theme = next;
                }
                repaint = true;
            }
            if repaint {
                self.watch_files(&mut watches, path);
                deadline = (!watches.complete).then(|| Instant::now() + Duration::from_secs(2));
                for (i, key) in self.config.pages[self.page].keys.iter().enumerate() {
                    let source = FaceSource::new(key, path);
                    if sources[i].as_ref() == Some(&source) {
                        continue;
                    }
                    let image = face::render(key, i, &self.theme, &font, path).or_else(|err| {
                        eprintln!("Key {} image: {err}", i + 1);
                        face::render(
                            &Key {
                                icon: String::new(),
                                ..key.clone()
                            },
                            i,
                            &self.theme,
                            &font,
                            path,
                        )
                    })?;
                    if last_faces[i] != image {
                        dev.paint(i, &image)?;
                        last_faces[i] = image;
                    }
                    sources[i] = Some(source);
                }
                state.set(format!(
                    "Connected · {}{}",
                    self.config.pages[self.page].name, config_error
                ));
            }
            repaint = false;
            dev.read_events()?;
            while let Some(event) = dev.events.pop_front() {
                repaint |= self.press(event);
            }
            if repaint {
                refresh = false;
                continue;
            }
            refresh = self.wait(Some(dev.as_fd()), &watches, deadline)?;
        }
    }

    fn watch_files(&self, watches: &mut Watches, path: &Path) {
        let themes = Theme::roots().into_iter().flat_map(|dir| {
            [
                dir.join("theme"),
                dir.join("theme/colors.toml"),
                dir.join("theme.name"),
            ]
        });
        let icons = self.config.pages[self.page]
            .keys
            .iter()
            .filter_map(|k| k.image_path(path));
        watches.files(
            std::iter::once(path.to_owned())
                .chain(themes)
                .chain(icons)
                .flat_map(file_targets),
        );
    }
}

#[derive(PartialEq, Eq)]
struct FaceSource {
    label: String,
    icon: String,
    // Inode and ctime also detect replacement with a file carrying the same mtime.
    image: Option<(u64, i64, i64)>,
}
impl FaceSource {
    fn new(key: &Key, path: &Path) -> Self {
        let image = key
            .image_path(path)
            .and_then(|p| fs::metadata(p).ok())
            .map(|m| (m.ino(), m.ctime(), m.ctime_nsec()));
        Self {
            label: key.label.clone(),
            icon: key.icon.clone(),
            image,
        }
    }
}

pub fn run() -> Result<()> {
    let dir = config::runtime();
    fs::create_dir_all(&dir)?;
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(dir.join("service.lock"))?;
    lock.try_lock()
        .map_err(|e| format!("Cannot claim keypad service: {e}"))?;
    let path = config::path();
    let mut state = Status {
        path: dir.join("status"),
        last: String::new(),
    };
    let mut session = Session {
        config: config::load(&path)?,
        theme: Theme::load(),
        page: 0,
        jobs: Vec::new(),
    };
    let mut devices = Watches::default();
    let mut backoff = Duration::from_secs(1);
    loop {
        devices.devices();
        let deadline = match device::discover() {
            Ok(node) => {
                match Device::connect(&node) {
                    Ok(mut dev) => {
                        backoff = Duration::from_secs(1);
                        if let Err(e) = session.connected(&mut dev, &mut state, &path) {
                            state.set(format!("Keypad error · {e}"));
                        }
                    }
                    Err(e) => state.set(format!("Waiting · {e}")),
                }
                // Retry failed handshakes even if the kernel keeps the same device node.
                let deadline = Instant::now() + backoff;
                backoff = (backoff * 2).min(Duration::from_secs(30));
                Some(deadline)
            }
            Err(e) => {
                let absent = e.kind() == io::ErrorKind::NotFound;
                state.set(format!("Waiting · {e}"));
                backoff = Duration::from_secs(1);
                if absent && devices.complete {
                    None
                } else {
                    Some(Instant::now() + Duration::from_secs(2))
                }
            }
        };
        session.wait(None, &devices, deadline)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    struct SimulatedPad {
        ready: File,
        replies: VecDeque<Vec<u8>>,
        tiles: u16,
        jpeg: Vec<u8>,
        jpeg_length: usize,
        marker: PathBuf,
        deadline: Instant,
    }
    impl AsFd for SimulatedPad {
        fn as_fd(&self) -> BorrowedFd<'_> {
            self.ready.as_fd()
        }
    }
    impl io::Write for SimulatedPad {
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
        fn write(&mut self, packet: &[u8]) -> io::Result<usize> {
            if packet[0] == 0x11 {
                assert_eq!(packet.len(), 20);
                self.replies.push_back(packet.to_vec());
                return Ok(20);
            }
            assert_eq!(packet.len(), 4095);
            assert_eq!(&packet[..4], &[0x14, 255, 2, 0x2b]);
            let first = packet[4] & 128 != 0;
            if first {
                assert_eq!(
                    u16::from_be_bytes([packet[9], packet[10]]),
                    23 + self.tiles % 3 * 158
                );
                assert_eq!(
                    u16::from_be_bytes([packet[11], packet[12]]),
                    6 + self.tiles / 3 * 158
                );
                self.jpeg.clear();
                self.jpeg_length = u16::from_be_bytes([packet[18], packet[19]]) as usize;
                if self.tiles == 0 {
                    let press = vec![0x13, 255, 2, 0, 0, 1, 1, 0];
                    self.replies.extend([press.clone(), press]);
                }
            }
            self.jpeg
                .extend_from_slice(&packet[if first { 20 } else { 5 }..]);
            if packet[4] & 64 != 0 {
                let decoded = image::load_from_memory(&self.jpeg[..self.jpeg_length]).unwrap();
                assert_eq!((decoded.width(), decoded.height()), (118, 118));
                self.tiles += 1;
            }
            self.replies
                .push_back(vec![0x11, 255, 2, 0x2b, packet[4], 0]);
            Ok(packet.len())
        }
    }
    impl io::Read for SimulatedPad {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            if let Some(report) = self.replies.pop_front() {
                out[..report.len()].copy_from_slice(&report);
                return Ok(report.len());
            }
            if self.tiles == 9 && self.marker.exists() {
                return Ok(0);
            }
            if Instant::now() >= self.deadline {
                return Err(io::ErrorKind::TimedOut.into());
            }
            Err(io::ErrorKind::WouldBlock.into())
        }
    }
    #[test]
    fn simulated_keypad_paints_all_keys_and_runs_one_action_per_press() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("keypad.toml");
        let marker = dir.path().join("presses");
        let mut config = Config::default();
        config.pages[0].keys[0].command = format!("echo press >> '{}'", marker.display());
        fs::write(&path, toml::to_string(&config).unwrap()).unwrap();
        let mut session = Session {
            config,
            theme: Theme::load(),
            page: 0,
            jobs: Vec::new(),
        };
        let pad = SimulatedPad {
            ready: File::open("/dev/null").unwrap(),
            replies: VecDeque::new(),
            tiles: 0,
            jpeg: vec![],
            jpeg_length: 0,
            marker: marker.clone(),
            deadline: Instant::now() + Duration::from_secs(3),
        };
        let mut device = Device::initialize(pad).unwrap();
        let mut state = Status {
            last: String::new(),
            path: dir.path().join("status"),
        };
        let err = session
            .connected(&mut device, &mut state, &path)
            .unwrap_err();
        assert!(err.to_string().contains("disconnected"), "{err}");
        for (child, _) in &mut session.jobs {
            child.wait().unwrap();
        }
        assert_eq!(fs::read_to_string(marker).unwrap(), "press\n");
    }
}
