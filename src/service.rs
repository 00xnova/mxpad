use crate::{
    config::{self, Config, Key, Result},
    device::{Device, Press},
    face,
    theme::Theme,
};
use ab_glyph::FontArc;
use std::{
    fs::{self, File, OpenOptions},
    io,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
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
    jobs: Vec<Child>,
    font: FontArc,
}
impl Session {
    fn reap(&mut self) {
        self.jobs.retain_mut(|child| match child.try_wait() {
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
                    Ok(Some(child)) => self.jobs.push(child),
                    Err(e) => eprintln!("Key {}: {e}", i + 1),
                    _ => {}
                }
                false
            }
        }
    }
    fn connected(
        &mut self,
        dev: &mut Device<impl io::Read + io::Write>,
        state: &mut Status,
        path: &Path,
    ) -> Result<()> {
        let mut tick = Instant::now();
        let mut repaint = true;
        let mut last_faces: [Vec<u8>; 9] = Default::default();
        let mut config_error = String::new();
        loop {
            if tick.elapsed() >= Duration::from_millis(750) {
                self.reap();
                match config::load(path) {
                    Ok(next) => {
                        config_error.clear();
                        if next != self.config {
                            self.config = next;
                            self.page = self.page.min(self.config.pages.len() - 1);
                            repaint = true;
                        }
                    }
                    Err(e) => config_error = format!(" · Config error: {e}"),
                }
                let next = Theme::load();
                if self.theme != next {
                    self.theme = next;
                    repaint = true;
                }
                tick = Instant::now();
            }
            if repaint {
                let keys = &self.config.pages[self.page].keys;
                for (i, key) in keys.iter().enumerate() {
                    let image =
                        face::render(key, i, &self.theme, &self.font, path).or_else(|err| {
                            eprintln!("Key {} image: {err}", i + 1);
                            let fallback = Key {
                                icon: String::new(),
                                ..key.clone()
                            };
                            face::render(&fallback, i, &self.theme, &self.font, path)
                        })?;
                    if last_faces[i] != image {
                        dev.paint(i, &image)?;
                        last_faces[i] = image;
                    }
                }
                repaint = false;
            }
            state.set(format!(
                "Connected · {}{}",
                self.config.pages[self.page].name, config_error
            ));
            dev.read_events()?;
            while let Some(event) = dev.events.pop_front() {
                repaint |= self.press(event);
            }
            thread::sleep(Duration::from_millis(16));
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
        font: face::font()?,
        page: 0,
        jobs: Vec::new(),
    };
    loop {
        session.reap();
        match Device::connect() {
            Ok(mut d) => {
                // Refresh before drawing after an unplug, even if the configuration changed offline.
                if let Ok(next) = config::load(&path) {
                    session.config = next;
                }
                session.page = session.page.min(session.config.pages.len() - 1);
                session.theme = Theme::load();
                if let Err(e) = session.connected(&mut d, &mut state, &path) {
                    state.set(format!("Keypad error · {e}"));
                }
            }
            Err(e) => state.set(format!("Waiting · {e}")),
        }
        thread::sleep(Duration::from_secs(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    struct SimulatedPad {
        replies: VecDeque<Vec<u8>>,
        tiles: u16,
        jpeg: Vec<u8>,
        jpeg_length: usize,
        marker: PathBuf,
        deadline: Instant,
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
            font: face::font().unwrap(),
            page: 0,
            jobs: Vec::new(),
        };
        let pad = SimulatedPad {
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
        for child in &mut session.jobs {
            child.wait().unwrap();
        }
        assert_eq!(fs::read_to_string(marker).unwrap(), "press\n");
    }
}
