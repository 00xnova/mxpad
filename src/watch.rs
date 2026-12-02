// Watch containing directories so atomic saves, theme swaps, and first-time
// creation of the configuration all wake the same event loop.
use rustix::{
    fs::inotify::{self, CreateFlags, ReadFlags, Reader, WatchFlags},
    io::Errno,
};
use std::{
    collections::HashMap,
    ffi::OsString,
    mem::MaybeUninit,
    os::{fd::OwnedFd, unix::ffi::OsStrExt},
    path::PathBuf,
};

#[derive(Default)]
pub struct Watches {
    pub fd: Option<OwnedFd>,
    names: HashMap<i32, Vec<OsString>>,
    hidraw: Option<i32>,
    pub complete: bool,
}

const MASK: WatchFlags = WatchFlags::CLOSE_WRITE
    .union(WatchFlags::ATTRIB)
    .union(WatchFlags::CREATE)
    .union(WatchFlags::DELETE)
    .union(WatchFlags::MOVE)
    .union(WatchFlags::DELETE_SELF)
    .union(WatchFlags::MOVE_SELF)
    .union(WatchFlags::ONLYDIR);

impl Watches {
    fn init(&mut self) {
        if self.fd.is_none() {
            self.fd = inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK).ok();
        }
        self.complete = self.fd.is_some();
    }

    pub fn devices(&mut self) {
        self.init();
        self.hidraw = self
            .fd
            .as_ref()
            .and_then(|fd| inotify::add_watch(fd, "/dev", MASK - WatchFlags::CLOSE_WRITE).ok());
        self.complete = self.hidraw.is_some();
    }

    pub fn files(&mut self, paths: impl IntoIterator<Item = PathBuf>) {
        self.init();
        let Some(fd) = &self.fd else { return };
        let mut names: HashMap<i32, Vec<OsString>> = HashMap::new();
        for path in paths {
            let mut target = path.as_path();
            loop {
                let Some((dir, name)) = target.parent().zip(target.file_name()) else {
                    self.complete = false;
                    break;
                };
                match inotify::add_watch(fd, dir, MASK) {
                    Ok(wd) => {
                        names.entry(wd).or_default().push(name.into());
                        break;
                    }
                    Err(Errno::NOENT | Errno::NOTDIR) => target = dir,
                    Err(_) => {
                        self.complete = false;
                        break;
                    }
                }
            }
        }
        for wd in self.names.keys().filter(|wd| !names.contains_key(wd)) {
            let _ = inotify::remove_watch(fd, *wd);
        }
        self.names = names;
    }

    pub fn changed(&self) -> std::io::Result<bool> {
        let Some(fd) = &self.fd else { return Ok(false) };
        let mut buf = [MaybeUninit::uninit(); 8192];
        let mut reader = Reader::new(fd, &mut buf);
        let mut changed = false;
        loop {
            let event = match reader.next() {
                Ok(event) => event,
                Err(Errno::AGAIN) => return Ok(changed),
                Err(Errno::INTR) => continue,
                Err(e) => return Err(e.into()),
            };
            let wd = event.wd();
            if event.events().contains(ReadFlags::QUEUE_OVERFLOW) {
                changed = true;
                continue;
            }
            if let Some(name) = event.file_name() {
                let bytes = name.to_bytes();
                changed |= self.hidraw == Some(wd) && bytes.starts_with(b"hidraw")
                    || self
                        .names
                        .get(&wd)
                        .is_some_and(|names| names.iter().any(|n| n.as_bytes() == bytes));
            } else {
                changed |= self.hidraw == Some(wd) || self.names.contains_key(&wd);
            }
        }
    }
}

// A separate watch on the link name catches symlink retargets; the resolved
// path also catches edits made at the link's destination.
pub fn file_targets(path: PathBuf) -> impl Iterator<Item = PathBuf> {
    let resolved = path.canonicalize().ok().filter(|p| p != &path);
    std::iter::once(path).chain(resolved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn watch_follows_creation_atomic_saves_and_directory_replacement() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("theme");
        let colors = dir.join("colors.toml");
        let mut watches = Watches::default();
        let arm = |w: &mut Watches| w.files([dir.clone(), colors.clone()]);
        arm(&mut watches);
        assert!(watches.complete);
        fs::write(root.path().join("unrelated"), "test").unwrap();
        assert!(!watches.changed().unwrap());
        fs::create_dir(&dir).unwrap();
        assert!(watches.changed().unwrap());
        arm(&mut watches);
        let swap = dir.join(".next");
        fs::write(&swap, "colors").unwrap();
        fs::rename(swap, &colors).unwrap();
        assert!(watches.changed().unwrap());
        fs::rename(&dir, root.path().join("old-theme")).unwrap();
        fs::create_dir(&dir).unwrap();
        assert!(watches.changed().unwrap());
        arm(&mut watches);
        fs::write(colors, "new theme").unwrap();
        assert!(watches.changed().unwrap());
    }
}
