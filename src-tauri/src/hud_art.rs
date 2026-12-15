// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Pictures for the native HUD, made once and kept small: a device picture
//! scaled into the 36×30 picture box (at twice that, for 200% screens), with
//! the faint light edge and shadow the web HUD drew, and the app's battery
//! icon turned on its side in the four tones.

use std::sync::OnceLock;

use base64::Engine;
use image::{imageops, GrayImage, Luma, Rgba, RgbaImage};

/// Pixels per HUD unit the pictures are made at.
pub(crate) const SCALE: u32 = 2;
/// The picture box, in HUD units.
pub(crate) const PICTURE_W: u32 = 36;
pub(crate) const PICTURE_H: u32 = 30;
/// The battery icon's own square, in HUD units (drawn 4 left and 12 up of its box).
pub(crate) const BATTERY_ICON: u32 = 46;

/// Premultiplied BGRA, top row first: what Direct2D takes as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Art {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) bgra: Vec<u8>,
}

impl Art {
    fn from_rgba(image: &RgbaImage) -> Self {
        let mut bgra = Vec::with_capacity(image.as_raw().len());
        for Rgba([r, g, b, a]) in image.pixels() {
            let mul = |c: u8| ((u16::from(c) * u16::from(*a) + 127) / 255) as u8;
            bgra.extend_from_slice(&[mul(*b), mul(*g), mul(*r), *a]);
        }
        Self { width: image.width(), height: image.height(), bgra }
    }
}

/// The bytes of a `data:` URI.
pub(crate) fn data_uri_bytes(uri: &str) -> Option<Vec<u8>> {
    let (head, body) = uri.strip_prefix("data:")?.split_once(',')?;
    if !head.ends_with(";base64") {
        return None;
    }
    base64::engine::general_purpose::STANDARD.decode(body.trim()).ok()
}

/// A device picture fitted into the picture box, centred, with a light edge
/// so a black mouse stays visible on a dark HUD and a soft shadow below.
pub(crate) fn picture(bytes: &[u8]) -> Option<Art> {
    let source = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (box_w, box_h) = (PICTURE_W * SCALE, PICTURE_H * SCALE);
    // Room for the edge and the shadow inside the box.
    let margin = 2 * SCALE;
    let fit = f64::min(
        f64::from(box_w - 2 * margin) / f64::from(source.width().max(1)),
        f64::from(box_h - 2 * margin) / f64::from(source.height().max(1)),
    );
    let width = ((f64::from(source.width()) * fit).round() as u32).max(1);
    let height = ((f64::from(source.height()) * fit).round() as u32).max(1);
    let scaled = imageops::resize(&source, width, height, imageops::FilterType::Lanczos3);
    let (x, y) = ((box_w - width) / 2, (box_h - height) / 2);

    let mut mask = GrayImage::new(box_w, box_h);
    for (px, py, pixel) in scaled.enumerate_pixels() {
        mask.put_pixel(px + x, py + y, Luma([pixel.0[3]]));
    }
    let glow = imageops::blur(&mask, 0.6 * SCALE as f32);
    let shadow = imageops::blur(&mask, 1.5 * SCALE as f32);

    let mut out = RgbaImage::new(box_w, box_h);
    let shadow_dy = SCALE;
    for (px, py, pixel) in out.enumerate_pixels_mut() {
        let below = py.checked_sub(shadow_dy).map_or(0, |sy| shadow.get_pixel(px, sy).0[0]);
        let shadow_a = f32::from(below) / 255.0 * 0.5;
        let glow_a = f32::from(glow.get_pixel(px, py).0[0]) / 255.0 * 0.55;
        // Light edge over the shadow: (255 * glow) over (0 * shadow).
        let a = glow_a + shadow_a * (1.0 - glow_a);
        let c = if a > 0.0 { 255.0 * glow_a / a } else { 0.0 };
        *pixel = Rgba([c as u8, c as u8, c as u8, (a * 255.0).round() as u8]);
    }
    imageops::overlay(&mut out, &scaled, i64::from(x), i64::from(y));
    Some(Art::from_rgba(&out))
}

/// How a battery level is coloured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tone {
    None,
    Good,
    Fair,
    Poor,
}

impl Tone {
    pub(crate) fn of(percent: Option<u8>) -> Self {
        match percent {
            None => Tone::None,
            Some(p) if p >= 50 => Tone::Good,
            Some(p) if p >= 20 => Tone::Fair,
            Some(_) => Tone::Poor,
        }
    }

    /// The level text's colour, 0xRRGGBB.
    pub(crate) fn color(self) -> u32 {
        match self {
            Tone::None => 0x4b_55_63,
            Tone::Good => 0x00_e6_76,
            Tone::Fair => 0xff_b3_00,
            Tone::Poor => 0xff_17_44,
        }
    }
}

/// The app icon on its side: grey for the empty part, and one per tone.
pub(crate) struct Batteries {
    pub(crate) empty: Art,
    pub(crate) good: Art,
    pub(crate) fair: Art,
    pub(crate) poor: Art,
}

impl Batteries {
    pub(crate) fn fill(&self, tone: Tone) -> Option<&Art> {
        match tone {
            Tone::None => None,
            Tone::Good => Some(&self.good),
            Tone::Fair => Some(&self.fair),
            Tone::Poor => Some(&self.poor),
        }
    }
}

fn saturate(image: &mut RgbaImage, amount: f32) {
    for pixel in image.pixels_mut() {
        let [r, g, b, _] = pixel.0.map(f32::from);
        let gray = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        for (channel, value) in pixel.0.iter_mut().zip([r, g, b]) {
            *channel = (gray + (value - gray) * amount).clamp(0.0, 255.0) as u8;
        }
    }
}

pub(crate) fn batteries() -> &'static Batteries {
    static BATTERIES: OnceLock<Batteries> = OnceLock::new();
    BATTERIES.get_or_init(|| {
        let size = BATTERY_ICON * SCALE;
        let icon = image::load_from_memory(include_bytes!("../icons/128x128.png"))
            .map(|icon| icon.to_rgba8())
            .unwrap_or_else(|_| RgbaImage::new(1, 1));
        // CSS rotate(90deg): clockwise.
        let base = imageops::resize(&imageops::rotate90(&icon), size, size, imageops::FilterType::Lanczos3);
        let mut empty = base.clone();
        for pixel in empty.pixels_mut() {
            let [r, g, b, a] = pixel.0.map(f32::from);
            let gray = (0.2126 * r + 0.7152 * g + 0.0722 * b) * 0.4;
            *pixel = Rgba([gray as u8, gray as u8, gray as u8, (a * 0.8) as u8]);
        }
        let toned = |degrees: i32, amount: f32| {
            let mut image = imageops::huerotate(&base, degrees);
            saturate(&mut image, amount);
            Art::from_rgba(&image)
        };
        Batteries {
            empty: Art::from_rgba(&empty),
            good: Art::from_rgba(&base),
            fair: toned(-75, 1.3),
            poor: toned(-115, 1.6),
        }
    })
}

/// How much of the icon's width (from the left) the fill covers: the web
/// HUD's `inset(calc(84% - level * 0.67%) 0 0 0)` before the quarter turn.
pub(crate) fn fill_fraction(level: u8) -> f32 {
    1.0 - (84.0 - f32::from(level.min(100)) * 0.67) / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_fits_the_box_and_keeps_its_shape() {
        let mut wide = RgbaImage::from_pixel(300, 100, Rgba([10, 20, 30, 255]));
        wide.put_pixel(0, 0, Rgba([0, 0, 0, 0]));
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(wide)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let art = picture(&png).unwrap();
        assert_eq!((art.width, art.height), (PICTURE_W * SCALE, PICTURE_H * SCALE));
        assert_eq!(art.bgra.len(), (art.width * art.height * 4) as usize);
        // The centre is the picture itself, premultiplied BGRA.
        let centre = ((art.height / 2 * art.width + art.width / 2) * 4) as usize;
        assert_eq!(&art.bgra[centre..centre + 4], &[30, 20, 10, 255]);
        assert!(picture(b"not a picture").is_none());
    }

    #[test]
    fn data_uris_and_levels() {
        assert_eq!(data_uri_bytes("data:image/png;base64,AAEC"), Some(vec![0, 1, 2]));
        assert_eq!(data_uri_bytes("/devices/x.png"), None);
        assert_eq!(Tone::of(Some(50)), Tone::Good);
        assert_eq!(Tone::of(Some(19)), Tone::Poor);
        assert_eq!(Tone::of(None), Tone::None);
        assert!((fill_fraction(100) - 0.83).abs() < 0.001);
        assert!((fill_fraction(0) - 0.16).abs() < 0.001);
    }

    #[test]
    fn the_battery_icons_are_made() {
        let all = batteries();
        assert_eq!(all.good.width, BATTERY_ICON * SCALE);
        assert_ne!(all.good.bgra, all.poor.bgra);
    }
}
