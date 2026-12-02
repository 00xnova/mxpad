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
    #[serde(default, skip_serializing_if = "RecentArtwork::is_empty")]
    pub recent: RecentArtwork,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecentArtwork {
    pub icons: Vec<String>,
    pub images: Vec<String>,
}

impl RecentArtwork {
    fn is_empty(&self) -> bool {
        self.icons.is_empty() && self.images.is_empty()
    }
    pub fn remember(items: &mut Vec<String>, value: &str) {
        items.retain(|item| item != value);
        items.insert(0, value.to_owned());
        items.truncate(12);
    }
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
            recent: RecentArtwork::default(),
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

#[derive(Clone, Debug)]
pub struct Change {
    pub page: usize,
    pub index: usize,
    pub page_name: String,
    pub before: Key,
    pub after: Key,
}

impl Change {
    pub fn new(config: &Config, page: usize, index: usize, after: Key) -> Self {
        let source = &config.pages[page];
        Self {
            page,
            index,
            page_name: source.name.clone(),
            before: source.keys[index].clone(),
            after,
        }
    }
    pub fn reverse(&self) -> Self {
        Self {
            before: self.after.clone(),
            after: self.before.clone(),
            ..self.clone()
        }
    }
}

// Re-read under the lock so other editors can safely edit unrelated keys.
// Validate every affected key before preparing images or applying a swap.
pub fn save_changes(
    path: &Path,
    changes: &mut [Change],
    prepare: impl FnOnce(&mut [Change], &mut RecentArtwork) -> Result<()>,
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
    for change in changes.iter() {
        let page = config
            .pages
            .get(change.page)
            .ok_or("Page removed on disk.")?;
        if page.name != change.page_name || page.keys.get(change.index) != Some(&change.before) {
            return Err("Key changed on disk. Cancel and reopen it.".into());
        }
    }
    prepare(changes, &mut config.recent)?;
    for change in changes {
        config.pages[change.page].keys[change.index] = change.after.clone();
    }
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

        let key = Key::new("Local", "!", "true");
        let save = |index, key| {
            save_changes(
                &path,
                &mut [Change::new(&original, 0, index, key)],
                |_, _| Ok(()),
            )
        };
        save(0, key.clone()).unwrap();
        save(1, key.clone()).unwrap();
        assert!(save(0, Key::default()).is_err());
        let actual = load(&path).unwrap();
        assert_eq!(&actual.pages[0].keys[..2], &[key.clone(), key]);
        assert_eq!(actual.pages[1], original.pages[1]);
    }
}
