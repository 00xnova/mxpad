use crate::config::Result;
use crate::theme::{Rgb, color};
use image::RgbaImage;
use ratatui::{Frame, layout::Rect};
use std::{path::Path, process::Command};

pub(super) struct Preview {
    pub(super) path: String,
    pixels: RgbaImage,
}

impl Preview {
    pub(super) fn load(path: &Path, field: &str) -> Result<Self> {
        let pixels = image::open(path)?.thumbnail(48, 24).to_rgba8();
        Ok(Self {
            path: field.to_owned(),
            pixels,
        })
    }

    pub(super) fn draw(&self, frame: &mut Frame, area: Rect, background: Rgb) {
        // Each upper half block represents two vertically adjacent image pixels.
        let max_w = u32::from(area.width);
        let max_h = u32::from(area.height) * 2;
        if max_w == 0 || max_h == 0 {
            return;
        }
        let (w, h) = self.pixels.dimensions();
        let scale = (max_w as f32 / w as f32)
            .min(max_h as f32 / h as f32)
            .min(1.);
        let w = ((w as f32 * scale).round() as u32).max(1);
        let h = ((h as f32 * scale).round() as u32).max(1);
        let left = area.x + (area.width - w as u16) / 2;
        let top = area.y + (area.height - h.div_ceil(2) as u16) / 2;
        let pixel = |x, y| {
            if y >= h {
                return color(background);
            }
            let rgba = self
                .pixels
                .get_pixel(x * self.pixels.width() / w, y * self.pixels.height() / h)
                .0;
            let alpha = u32::from(rgba[3]);
            color(std::array::from_fn(|i| {
                ((u32::from(rgba[i]) * alpha + u32::from(background[i]) * (255 - alpha) + 127)
                    / 255) as u8
            }))
        };
        for y in (0..h).step_by(2) {
            for x in 0..w {
                frame.buffer_mut()[(left + x as u16, top + (y / 2) as u16)]
                    .set_char('▀')
                    .set_fg(pixel(x, y))
                    .set_bg(pixel(x, y + 1));
            }
        }
    }
}

pub(super) fn choose(current: Option<&Path>) -> Result<Option<Preview>> {
    let mut dialog = Command::new("zenity");
    // GTK startup failures can use exit code 1, Zenity’s default for Cancel.
    const CANCELLED: i32 = 2;
    dialog
        .env("ZENITY_OK", "0")
        .env("ZENITY_CANCEL", CANCELLED.to_string())
        .env("ZENITY_ESC", CANCELLED.to_string())
        .env("ZENITY_ERROR", "255")
        .args([
            "--file-selection",
            "--title=Choose a button image",
            "--file-filter=PNG and JPEG images | *.png *.jpg *.jpeg *.PNG *.JPG *.JPEG",
            "--file-filter=All files | *",
        ]);
    if let Some(file) = current.filter(|path| path.is_file()) {
        dialog.arg("--filename").arg(file);
    }
    let output = dialog
        .output()
        .map_err(|e| format!("Could not open the image browser · {e}"))?;
    if output.status.code() == Some(CANCELLED) {
        return Ok(None);
    }
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "Image browser · {}",
            stderr
                .lines()
                .rfind(|s| !s.is_empty())
                .unwrap_or("could not open the dialog")
        )
        .into());
    }
    let output =
        std::str::from_utf8(&output.stdout).map_err(|_| "Image paths must be valid UTF-8")?;
    let path = output.strip_suffix('\n').unwrap_or(output);
    if !Path::new(path).is_absolute() {
        return Err("The image browser did not return a local file".into());
    }
    Preview::load(Path::new(path), path)
        .map(Some)
        .map_err(|e| format!("Could not read the selected image · {e}").into())
}

// Publish a complete, validated file before the profile begins referencing it.
// The content-derived directory lets keys share an import without collisions
// between different files with the same name.
pub(super) fn import(source: &Path, profile: &Path) -> Result<String> {
    use sha2::{Digest, Sha256};
    use std::{fs, io::Write};
    let bytes = fs::read(source)?;
    let format = image::ImageFormat::from_path(source)?;
    image::load_from_memory_with_format(&bytes, format)?;
    let name = source
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("Invalid image filename")?;
    let relative = Path::new("artwork")
        .join(format!("{:x}", Sha256::digest(&bytes)))
        .join(name);
    let dest = profile
        .parent()
        .ok_or("Missing profile directory")?
        .join(&relative);
    if !dest.is_file() || fs::read(&dest)? != bytes {
        let dir = dest.parent().unwrap();
        fs::create_dir_all(dir)?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        tmp.write_all(&bytes)?;
        tmp.as_file().sync_all()?;
        tmp.persist(&dest)?;
        fs::File::open(dir)?.sync_all()?;
    }
    Ok(relative.to_str().unwrap().to_owned())
}
