use serde::{Deserialize, Serialize};
use std::{
    env, fs, io,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub fn home() -> PathBuf {
    env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}
pub fn xdg(var: &str, fallback: &str) -> PathBuf {
    env::var_os(var)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home().join(fallback))
}
pub fn path() -> PathBuf {
    xdg("XDG_CONFIG_HOME", ".config").join("mxpad/keypad.toml")
}
pub fn runtime() -> PathBuf {
    env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| xdg("XDG_STATE_HOME", ".local/state"))
        .join("mxpad")
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Key {
    pub label: String,
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub command: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Page {
    pub name: String,
    pub keys: [Key; 9],
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    pub pages: Vec<Page>,
}

impl Key {
    fn new(label: &str, icon: &str, command: &str) -> Self {
        Self {
            label: label.into(),
            icon: icon.into(),
            command: command.into(),
        }
    }
    pub fn image_path(&self, config: &Path) -> Option<PathBuf> {
        image_path(&self.icon, config)
    }
}

pub fn image_path(value: &str, config: &Path) -> Option<PathBuf> {
    let value = value.trim();
    let path = Path::new(value);
    if let Some(rest) = value.strip_prefix("~/") {
        return Some(home().join(rest));
    }
    let extension = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    (value.contains('/') || matches!(extension.as_str(), "jpg" | "jpeg" | "png"))
        .then(|| config.parent().unwrap_or(Path::new(".")).join(path))
}
impl Default for Config {
    fn default() -> Self {
        // Material Design numbered keycaps in OpenMono Nerd.
        const WORKSPACE_ICONS: [&str; 9] = [
            "\u{f03a6}",
            "\u{f03a9}",
            "\u{f03ac}",
            "\u{f03ae}",
            "\u{f03b0}",
            "\u{f03b5}",
            "\u{f03b8}",
            "\u{f03bb}",
            "\u{f03be}",
        ];
        let desktop = Page {
            name: "Desktop".into(),
            keys: [
                Key::new("Terminal", "\u{ea85}", "omarchy launch terminal"),
                Key::new("Browser", "\u{eb01}", "omarchy launch browser"),
                Key::new("Files", "\u{eaf7}", "omarchy launch nautilus cwd"),
                Key::new(
                    "Screenshot",
                    "\u{f0100}",
                    "omarchy capture screenshot region",
                ),
                Key::new(
                    "Workspace 2",
                    WORKSPACE_ICONS[1],
                    "hyprctl dispatch 'o.workspaces.focus(2)'",
                ),
                Key::new("Night light", "\u{f0594}", "omarchy toggle nightlight"),
                Key::new(
                    "Volume down",
                    "\u{f075e}",
                    "omarchy audio output volume lower",
                ),
                Key::new(
                    "Mute",
                    "\u{f075f}",
                    "omarchy audio output volume mute-toggle",
                ),
                Key::new(
                    "Volume up",
                    "\u{f075d}",
                    "omarchy audio output volume raise",
                ),
            ],
        };
        let workspaces = Page {
            name: "Workspaces".into(),
            keys: std::array::from_fn(|i| {
                let n = i + 1;
                Key::new(
                    &format!("Workspace {n}"),
                    WORKSPACE_ICONS[i],
                    &format!("hyprctl dispatch 'o.workspaces.focus({n})'"),
                )
            }),
        };
        Self {
            pages: vec![desktop, workspaces],
        }
    }
}
pub fn load(path: &Path) -> Result<Config> {
    match fs::read_to_string(path) {
        Ok(data) => {
            let config: Config = toml::from_str(&data)?;
            if config.pages.is_empty() {
                return Err("At least one keypad page is required".into());
            }
            Ok(config)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Config::default()),
        Err(e) => Err(e.into()),
    }
}

// Serialize read/modify/write across editors. Each save merges just the selected key.
pub fn save_key(
    path: &Path,
    page: usize,
    index: usize,
    original: &Page,
    key: Key,
) -> Result<Config> {
    let dir = path.parent().ok_or("Missing configuration directory")?;
    fs::create_dir_all(dir)?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .mode(0o600)
        .open(path.with_extension("lock"))?;
    lock.lock()?;
    let mut config = load(path)?;
    let dest = config
        .pages
        .get_mut(page)
        .ok_or("Page removed on disk. Reopen the editor.")?;
    if original.name != dest.name || original.keys[index] != dest.keys[index] {
        return Err("Key changed on disk. Cancel and reopen it.".into());
    }
    dest.keys[index] = key;
    atomic_write(path, toml::to_string_pretty(&config)?.as_bytes())?;
    Ok(config)
}

pub fn atomic_write(path: &Path, data: &[u8]) -> io::Result<()> {
    use io::Write;
    let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(data)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    fs::File::open(dir)?.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn concurrent_edits_merge_but_conflicting_edits_preserve_the_first_save() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("profile.toml");
        let original = load(&path).unwrap();
        let page = &original.pages[0];
        let key = Key::new("Local", "!", "true");
        save_key(&path, 0, 0, page, key.clone()).unwrap();
        save_key(&path, 0, 1, page, key.clone()).unwrap();
        assert!(save_key(&path, 0, 0, page, Key::default()).is_err());
        let actual = load(&path).unwrap();
        assert_eq!(&actual.pages[0].keys[..2], &[key.clone(), key]);
        assert_eq!(actual.pages[1], original.pages[1]);
    }
}
