use crate::config::{home, xdg};
use ratatui::style::Color;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

pub type Rgb = [u8; 3];
pub fn color(v: Rgb) -> Color {
    Color::Rgb(v[0], v[1], v[2])
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Theme {
    pub name: String,
    pub bg: Rgb,
    pub panel: Rgb,
    pub text: Rgb,
    pub dim: Rgb,
    pub accent: Rgb,
    pub select: Rgb,
    pub error: Rgb,
}
fn rgb(value: &str) -> Option<Rgb> {
    let s = value.strip_prefix('#').unwrap_or(value);
    if s.len() != 6 || !s.is_ascii() {
        return None;
    }
    let n = u32::from_str_radix(s, 16).ok()?;
    Some([(n >> 16) as u8, (n >> 8) as u8, n as u8])
}
impl Theme {
    pub fn roots() -> [PathBuf; 3] {
        [
            xdg("XDG_STATE_HOME", ".local/state").join("omarchy/current"),
            home().join(".local/state/omarchy/current"),
            xdg("XDG_CONFIG_HOME", ".config").join("omarchy/current"),
        ]
    }
    pub fn load() -> Self {
        Self::roots()
            .iter()
            .find_map(|p| Self::at(p))
            .unwrap_or_else(|| Self::from_values("Fallback".into(), &BTreeMap::new()))
    }
    pub fn at(dir: &Path) -> Option<Self> {
        let path = dir.join("theme/colors.toml");
        let raw = fs::read_to_string(path).ok()?;
        let colors = toml::from_str::<BTreeMap<String, toml::Value>>(&raw).ok()?;
        let name = fs::read_to_string(dir.join("theme.name"))
            .ok()
            .or_else(|| {
                fs::read_link(dir.join("theme"))
                    .ok()
                    .and_then(|p: PathBuf| p.file_name().map(|n| n.to_string_lossy().into()))
            })
            .unwrap_or_else(|| "Omarchy".into());
        Some(Self::from_values(name.trim().into(), &colors))
    }
    fn from_values(name: String, values: &BTreeMap<String, toml::Value>) -> Self {
        let get = |names: &[&str], fallback| {
            names
                .iter()
                .find_map(|n| rgb(values.get(*n)?.as_str()?))
                .unwrap_or(fallback)
        };
        let bg = get(&["background"], [22, 24, 31]);
        let text = get(&["foreground"], [220, 222, 230]);
        let mix = |a: Rgb, b: Rgb, k: u16| {
            std::array::from_fn(|i| ((a[i] as u16 * (100 - k) + b[i] as u16 * k) / 100) as u8)
        };
        let accent = get(&["accent", "color4", "blue"], [124, 158, 224]);
        Self {
            name,
            bg,
            text,
            accent,
            panel: get(&["lighter_background"], mix(bg, text, 6)),
            select: get(&["selection", "selection_background"], mix(bg, accent, 25)),
            dim: get(&["muted", "dark_foreground"], mix(text, bg, 30)),
            error: get(&["red", "color1"], [233, 99, 103]),
        }
    }
}
