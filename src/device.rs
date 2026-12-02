// MX Creative Keypad report formats documented by LogiLinux and
// node-logitech-mx-creative-console. See notices/ for the upstream licenses.
use crate::config::Result;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use std::os::fd::{AsFd, BorrowedFd};
use std::{
    collections::VecDeque,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

const HID_ID: &str = "HID_ID=0003:0000046D:0000C354";
const REPORT_SIZE: usize = 4095;
pub const TILE: u16 = 118;

pub fn discover() -> io::Result<PathBuf> {
    for entry in fs::read_dir("/sys/class/hidraw")? {
        let entry = entry?;
        let info = fs::read_to_string(entry.path().join("device/uevent")).unwrap_or_default();
        if info.lines().any(|l| l == HID_ID) {
            return Ok(Path::new("/dev").join(entry.file_name()));
        }
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        "waiting for MX Creative Keypad (046d:c354)",
    ))
}
pub fn open(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display())))?;
    // Verify the open descriptor too: hidraw numbers can be reused during a reconnect.
    let mut info = [0u32; 2];
    // HIDIOCGRAWINFO is _IOR('H', 3, struct hidraw_devinfo), 8 bytes on Arch Linux.
    use std::os::fd::AsRawFd;
    if unsafe { libc::ioctl(file.as_raw_fd(), 0x80084803, info.as_mut_ptr()) } < 0 {
        return Err(io::Error::last_os_error());
    }
    let ids = info[1].to_ne_bytes();
    if info[0] != 3
        || u16::from_ne_bytes([ids[0], ids[1]]) != 0x046d
        || u16::from_ne_bytes([ids[2], ids[3]]) != 0xc354
    {
        return Err(io::Error::other("device changed during discovery"));
    }
    Ok(file)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    Key(usize),
    Page(i32),
}

#[derive(Default)]
struct Buttons {
    grid: u16,
    nav: u16,
}
impl Buttons {
    fn update(&mut self, report: &[u8], events: &mut VecDeque<Press>) {
        match report {
            [0x13, 0xff, 2, 0, _, 1, codes @ ..] if !codes.is_empty() => {
                let mut now = 0;
                for &code in codes.iter().take_while(|&&code| code != 0) {
                    if (1..=9).contains(&code) {
                        now |= 1u16 << (code - 1);
                    }
                }
                for i in 0..9 {
                    if now & !self.grid & (1 << i) != 0 {
                        events.push_back(Press::Key(i));
                    }
                }
                self.grid = now;
            }
            [0x11, 0xff, 0x0b, 0, ids @ ..] if ids.len() >= 2 => {
                let mut now = 0;
                for pair in ids.as_chunks::<2>().0.iter().take_while(|p| **p != [0, 0]) {
                    match pair {
                        [1, 0xa1] => now |= 1,
                        [1, 0xa2] => now |= 2,
                        _ => {}
                    }
                }
                for (bit, dir) in [(1, -1), (2, 1)] {
                    if now & !self.nav & bit != 0 {
                        events.push_back(Press::Page(dir));
                    }
                }
                self.nav = now;
            }
            _ => {}
        }
    }
}
pub struct Device<T = File> {
    file: T,
    buttons: Buttons,
    pub events: VecDeque<Press>,
}
impl Device {
    pub fn connect(path: &Path) -> Result<Self> {
        Self::initialize(open(path)?)
    }
}
impl<T: AsFd> AsFd for Device<T> {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.file.as_fd()
    }
}
impl<T: Read + Write + AsFd> Device<T> {
    pub(crate) fn initialize(file: T) -> Result<Self> {
        let mut device = Self {
            file,
            buttons: Buttons::default(),
            events: VecDeque::new(),
        };
        for id in [0xa1, 0xa2] {
            let mut packet = [0u8; 20];
            packet[..7].copy_from_slice(&[0x11, 0xff, 0x0b, 0x3b, 1, id, 3]);
            device.request(&packet)?;
        }
        Ok(device)
    }
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self.file.read(buf) {
            Ok(0) => Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "keypad disconnected",
            )),
            Err(e)
                if e.kind() == io::ErrorKind::WouldBlock
                    || e.kind() == io::ErrorKind::Interrupted =>
            {
                Ok(0)
            }
            other => other,
        }
    }
    pub fn read_events(&mut self) -> Result<()> {
        let mut buf = [0u8; 64];
        for _ in 0..64 {
            let n = self.read(&mut buf)?;
            if n == 0 {
                break;
            }
            self.buttons.update(&buf[..n], &mut self.events);
        }
        Ok(())
    }
    // HID++ replies echo the feature and software/function byte. Preserve button
    // reports interleaved with drawing so updating a face never eats a press.
    fn request(&mut self, packet: &[u8]) -> Result<u8> {
        if self.file.write(packet)? != packet.len() {
            return Err("incomplete HID report write".into());
        }
        let deadline = Instant::now() + Duration::from_millis(650);
        let mut buf = [0u8; 64];
        while Instant::now() < deadline {
            let n = self.read(&mut buf)?;
            let report = &buf[..n];
            if report.len() >= 6 && report[1..4] == packet[1..4] {
                return Ok(report[5]);
            }
            if report.len() >= 6 && report[1..3] == [0xff, 0xff] && report[3..5] == packet[2..4] {
                return Err(format!("keypad rejected HID request ({:#04x})", report[5]).into());
            }
            self.buttons.update(report, &mut self.events);
            if n == 0 {
                let timeout =
                    Timespec::try_from(deadline.saturating_duration_since(Instant::now()))?;
                let mut input = [PollFd::new(&self.file, PollFlags::IN)];
                match poll(&mut input, Some(&timeout)) {
                    Ok(_) | Err(rustix::io::Errno::INTR) => {}
                    Err(e) => return Err(e.into()),
                }
            }
        }
        Err("keypad did not acknowledge a HID report".into())
    }
    pub fn paint(&mut self, key: usize, jpeg: &[u8]) -> Result<()> {
        let packets = image_packets(key, jpeg)?;
        let deadline = Instant::now() + Duration::from_secs(2);
        'retry: loop {
            for packet in &packets {
                match self.request(packet)? {
                    0 => {}
                    0xfb if Instant::now() < deadline => {
                        thread::sleep(Duration::from_millis(12));
                        continue 'retry;
                    }
                    status => {
                        return Err(format!("LCD key {} returned {status:#04x}", key + 1).into());
                    }
                }
            }
            return Ok(());
        }
    }
}
fn image_packets(key: usize, data: &[u8]) -> Result<Vec<Vec<u8>>> {
    if key >= 9 || data.is_empty() || data.len() > u16::MAX as usize {
        return Err("invalid LCD image".into());
    }
    let mut offset = 0;
    let mut packets = Vec::new();
    while offset < data.len() {
        let first = offset == 0;
        let header = if first { 20 } else { 5 };
        let size = (REPORT_SIZE - header).min(data.len() - offset);
        let mut packet = vec![0u8; REPORT_SIZE];
        packet[..4].copy_from_slice(&[0x14, 0xff, 2, 0x2b]);
        packet[4] = (packets.len() as u8 + 1) | 0x20;
        if first {
            packet[4] |= 0x80;
            packet[5..9].copy_from_slice(&[1, 0, 1, 0]);
            for (offset, n) in [
                (9, 23 + 158 * (key as u16 % 3)),
                (11, 6 + 158 * (key as u16 / 3)),
                (13, TILE),
                (15, TILE),
                (18, data.len() as u16),
            ] {
                packet[offset..offset + 2].copy_from_slice(&n.to_be_bytes());
            }
        }
        packet[header..header + size].copy_from_slice(&data[offset..offset + size]);
        offset += size;
        if offset == data.len() {
            packet[4] |= 0x40;
        }
        packets.push(packet);
    }
    Ok(packets)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn press_edges_survive_acks_and_simultaneous_keys() {
        let mut b = Buttons::default();
        let mut e = VecDeque::new();
        for r in [
            &[0x13, 255, 2, 0, 8, 1, 1, 9, 0][..],
            &[0x11, 255, 2, 0x2b, 0, 0],
            &[0x13, 255, 2, 0, 8, 1, 1, 0],
            &[0x13, 255, 2, 0, 8, 1, 0],
            &[0x13, 255, 2, 0, 8, 1, 1, 0],
            &[0x11, 255, 11, 0, 1, 0xa2, 0, 0],
            &[0x11, 255, 11, 0, 1, 0xa2, 0, 0],
        ] {
            b.update(r, &mut e);
        }
        assert_eq!(
            e,
            [Press::Key(0), Press::Key(8), Press::Key(0), Press::Page(1)]
        );
    }
    #[test]
    fn splits_at_report_boundaries() {
        for len in [4075, 4076, 8165, 8166] {
            let bytes = (0..len).map(|n| n as u8).collect::<Vec<_>>();
            let p = image_packets(8, &bytes).unwrap();
            let mut recovered = Vec::new();
            for (i, part) in p.iter().enumerate() {
                assert_eq!(part.len(), 4095);
                assert_eq!(
                    part[4],
                    (i as u8 + 1)
                        | 32
                        | if i == 0 { 128 } else { 0 }
                        | if i + 1 == p.len() { 64 } else { 0 }
                );
                recovered.extend_from_slice(&part[if i == 0 { 20 } else { 5 }..]);
            }
            assert_eq!(&recovered[..len], bytes);
            assert_eq!(&p[0][9..17], &[1, 83, 1, 66, 0, 118, 0, 118]);
        }
    }
}
