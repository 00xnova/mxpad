use crate::{
    config::{Key, Result},
    device::TILE,
    theme::{Rgb, Theme},
};
use ab_glyph::{Font, FontArc, PxScale, ScaleFont, point};
use image::{RgbImage, codecs::jpeg::JpegEncoder, imageops::overlay};
use std::{fs, path::Path, process::Command};

pub fn font() -> Result<FontArc> {
    let out = Command::new("fc-match")
        .args(["-f", "%{file}", "monospace"])
        .output()?;
    let path = std::str::from_utf8(&out.stdout)?.trim();
    if !out.status.success() || path.is_empty() {
        return Err("fontconfig could not find a monospace font".into());
    }
    Ok(FontArc::try_from_vec(fs::read(path)?)?)
}
fn text(img: &mut RgbImage, font: &FontArc, value: &str, mid_y: f32, max_size: f32, color: Rgb) {
    if value.is_empty() {
        return;
    }
    let scaled = font.as_scaled(max_size);
    let width: f32 = value
        .chars()
        .map(|c| scaled.h_advance(scaled.glyph_id(c)))
        .sum();
    let scale = PxScale::from(max_size * (106. / width.max(1.)).min(1.));
    let scaled = font.as_scaled(scale);
    let width: f32 = value
        .chars()
        .map(|c| scaled.h_advance(scaled.glyph_id(c)))
        .sum();
    let mut x = (img.width() as f32 - width) / 2.;
    let y = mid_y + (scaled.ascent() + scaled.descent()) / 2.;
    for ch in value.chars() {
        let id = scaled.glyph_id(ch);
        if let Some(outline) = font.outline_glyph(id.with_scale_and_position(scale, point(x, y))) {
            let bounds = outline.px_bounds();
            outline.draw(|dx, dy, alpha| {
                let x = bounds.min.x as i32 + dx as i32;
                let y = bounds.min.y as i32 + dy as i32;
                if let Some(pixel) = img.get_pixel_mut_checked(x as u32, y as u32) {
                    for (v, target) in pixel.0.iter_mut().zip(color) {
                        *v = (*v as f32 * (1. - alpha) + target as f32 * alpha).round() as u8;
                    }
                }
            });
        }
        x += scaled.h_advance(id);
    }
}
pub fn render(
    key: &Key,
    index: usize,
    theme: &Theme,
    font: &FontArc,
    config: &Path,
) -> Result<Vec<u8>> {
    let size = u32::from(TILE);
    let mut img = RgbImage::from_pixel(size, size, image::Rgb(theme.bg));
    if let Some(path) = key.image_path(config) {
        let icon = image::open(&path)
            .map_err(|e| format!("{}: {e}", path.display()))?
            .thumbnail(94, 72)
            .to_rgba8();
        let mut background = image::DynamicImage::ImageRgb8(img).into_rgba8();
        let x = (size - icon.width()) / 2;
        let y = (78 - icon.height()) / 2 + 3;
        overlay(&mut background, &icon, i64::from(x), i64::from(y));
        img = image::DynamicImage::ImageRgba8(background).into_rgb8();
    } else {
        let glyph = if key.icon.trim().is_empty() {
            (index + 1).to_string()
        } else {
            key.icon.chars().take(16).collect()
        };
        text(&mut img, font, &glyph, 42., 55., theme.accent);
    }
    for x in 12..size - 12 {
        img.put_pixel(x, 81, image::Rgb(theme.select));
    }
    let label = key.label.chars().take(26).collect::<String>();
    text(&mut img, font, &label, 98., 22., theme.text);
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, 85).encode_image(&img)?;
    Ok(jpeg)
}
