// Copyright (c) 2026 AxthrowA. All rights reserved.
//! The local picture database: every product picture and brand mark fetched
//! from a brand's site is kept as a PNG under
//! `%LOCALAPPDATA%\Battery Hub\images`, indexed in `index.json`.
//!
//! Pictures arrive as JPEG, PNG or WebP; each is decoded, scaled down and
//! stored as PNG, so the database holds one format. A search that found
//! nothing is remembered too, and not repeated for a week.

use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::images::Lookup;
use crate::now_ms;

const PRODUCT_MAX_SIDE: u32 = 800;
const LOGO_MAX_SIDE: u32 = 256;
const RETRY_MISS_AFTER_MS: u64 = 7 * 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Product,
    Logo,
}

impl Kind {
    fn folder(self) -> &'static str {
        match self {
            Kind::Product => "products",
            Kind::Logo => "logos",
        }
    }

    fn max_side(self) -> u32 {
        match self {
            Kind::Product => PRODUCT_MAX_SIDE,
            Kind::Logo => LOGO_MAX_SIDE,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct Entry {
    brand: String,
    model: String,
    /// Relative to the database folder.
    file: String,
    fetched_ms: u64,
    /// The stored PNG has had its plain light background taken out. Pictures
    /// stored before that are cleaned once, the next time they are read.
    #[serde(default)]
    cleaned: bool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Index {
    #[serde(default)]
    products: BTreeMap<String, Entry>,
    #[serde(default)]
    logos: BTreeMap<String, Entry>,
    /// Searches that found nothing, by key, with when.
    #[serde(default)]
    misses: BTreeMap<String, u64>,
}

impl Index {
    fn entries(&mut self, kind: Kind) -> &mut BTreeMap<String, Entry> {
        match kind {
            Kind::Product => &mut self.products,
            Kind::Logo => &mut self.logos,
        }
    }
}

/// Index reads and writes from the logo and product lookups do not interleave.
static LOCK: Mutex<()> = Mutex::new(());

fn slug(text: &str) -> String {
    let mut out = String::new();
    for c in text.trim().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_string()
}

fn key(kind: Kind, brand: &str, model: &str) -> String {
    match kind {
        Kind::Product => format!("{}/{}", slug(brand), slug(model)),
        Kind::Logo => slug(brand),
    }
}

fn default_root() -> Option<PathBuf> {
    Some(crate::store::data_folder()?.join("images"))
}

fn load(root: &Path) -> Index {
    std::fs::read(root.join("index.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn save(root: &Path, index: &Index) {
    let Ok(json) = serde_json::to_vec_pretty(index) else { return };
    let _ = crate::store::write_whole(&root.join("index.json"), &json);
}

const MAX_DECODE_SIDE: u32 = 4096;
const MAX_DECODE_ALLOC: u64 = 64 * 1024 * 1024;

/// A channel at or above this, on every channel, is background white.
const LIGHT: u8 = 232;
/// Share of the border that must be light before anything is taken out: a
/// photo with a real backdrop keeps it.
const LIGHT_BORDER_SHARE: f32 = 0.9;
/// Left after cleaning, or the cleaning is undone: a white product on white.
const MIN_KEPT_SHARE: f32 = 0.02;
/// How far a pixel may be from the backdrop's own colour and still be taken
/// out. A studio backdrop is one flat colour; a highlight on a white product
/// is close to white but rarely that close to the backdrop.
const BACKDROP_TOLERANCE: u8 = 6;
/// Transparent margin kept around the product after trimming.
const TRIM_PADDING: u32 = 4;

fn is_light(pixel: &image::Rgba<u8>) -> bool {
    pixel.0[3] == 255 && pixel.0[..3].iter().all(|channel| *channel >= LIGHT)
}

/// A product shot on a plain light background, as a cutout: every light pixel
/// that reaches the border through other light pixels becomes transparent,
/// then the empty margin is trimmed. Light parts inside the product stay,
/// since the fill cannot reach them. A picture without such a background, or
/// one the fill would empty, comes back unchanged.
fn cut_out(picture: image::DynamicImage) -> image::DynamicImage {
    let mut rgba = picture.to_rgba8();
    let (width, height) = rgba.dimensions();
    if width < 3 || height < 3 {
        return picture;
    }
    let border: Vec<(u32, u32)> = (0..width)
        .flat_map(|x| [(x, 0), (x, height - 1)])
        .chain((1..height - 1).flat_map(|y| [(0, y), (width - 1, y)]))
        .collect();
    let light = border
        .iter()
        .filter(|(x, y)| is_light(rgba.get_pixel(*x, *y)))
        .count();
    if (light as f32) < border.len() as f32 * LIGHT_BORDER_SHARE {
        return picture;
    }

    // The backdrop's colour: the commonest light colour on the border.
    let mut counts: std::collections::HashMap<[u8; 3], usize> = std::collections::HashMap::new();
    for (x, y) in &border {
        let pixel = rgba.get_pixel(*x, *y);
        if is_light(pixel) {
            *counts.entry([pixel.0[0], pixel.0[1], pixel.0[2]]).or_default() += 1;
        }
    }
    let Some(backdrop) = counts.into_iter().max_by_key(|(_, count)| *count).map(|(colour, _)| colour) else {
        return picture;
    };
    let is_backdrop = |pixel: &image::Rgba<u8>| {
        pixel.0[3] == 255
            && pixel.0[..3].iter().zip(backdrop).all(|(channel, wanted)| channel.abs_diff(wanted) <= BACKDROP_TOLERANCE)
    };
    let mut stack: Vec<(u32, u32)> =
        border.into_iter().filter(|(x, y)| is_backdrop(rgba.get_pixel(*x, *y))).collect();
    let mut cleared = 0u64;
    while let Some((x, y)) = stack.pop() {
        let pixel = rgba.get_pixel_mut(x, y);
        if !is_backdrop(pixel) {
            continue;
        }
        pixel.0[3] = 0;
        cleared += 1;
        if x > 0 {
            stack.push((x - 1, y));
        }
        if y > 0 {
            stack.push((x, y - 1));
        }
        if x + 1 < width {
            stack.push((x + 1, y));
        }
        if y + 1 < height {
            stack.push((x, y + 1));
        }
    }
    let area = u64::from(width) * u64::from(height);
    if ((area - cleared) as f32) < area as f32 * MIN_KEPT_SHARE {
        return picture;
    }

    let (mut left, mut top, mut right, mut bottom) = (width, height, 0, 0);
    for (x, y, pixel) in rgba.enumerate_pixels() {
        if pixel.0[3] > 0 {
            left = left.min(x);
            top = top.min(y);
            right = right.max(x);
            bottom = bottom.max(y);
        }
    }
    // What the fill left was see-through already.
    if left > right {
        return picture;
    }
    let left = left.saturating_sub(TRIM_PADDING);
    let top = top.saturating_sub(TRIM_PADDING);
    let right = (right + TRIM_PADDING).min(width - 1);
    let bottom = (bottom + TRIM_PADDING).min(height - 1);
    image::DynamicImage::ImageRgba8(
        image::imageops::crop_imm(&rgba, left, top, right - left + 1, bottom - top + 1).to_image(),
    )
}

/// A stored product PNG with its light background taken out, as PNG.
fn clean_png(png: &[u8]) -> Option<Vec<u8>> {
    let picture = cut_out(image::load_from_memory(png).ok()?);
    let mut out = std::io::Cursor::new(Vec::new());
    picture.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

/// Any JPEG, PNG or WebP, scaled to fit `max_side` (never up), as PNG.
pub fn to_png(bytes: &[u8], max_side: u32) -> Option<Vec<u8>> {
    // A small file can claim a huge size; refuse it before decoding instead
    // of letting the tray process allocate for it (the crate allows 512 MiB).
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_DECODE_SIDE);
    limits.max_image_height = Some(MAX_DECODE_SIDE);
    limits.max_alloc = Some(MAX_DECODE_ALLOC);
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?;
    reader.limits(limits);
    let mut picture = reader.decode().ok()?;
    if picture.width().max(picture.height()) > max_side {
        picture = picture.resize(max_side, max_side, image::imageops::FilterType::Lanczos3);
    }
    let mut out = std::io::Cursor::new(Vec::new());
    picture.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

fn png_uri(png: &[u8]) -> String {
    format!("data:image/png;base64,{}", STANDARD.encode(png))
}

/// A picture from the database bundled with the app, as a data URI. The
/// bundle holds WebP; PNG is still accepted. A missing asset resolves to
/// index.html, so anything that is not one of the two is refused.
pub fn bundled_uri(bytes: &[u8]) -> Option<String> {
    let mime = if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        "image/png"
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        "image/webp"
    } else {
        return None;
    };
    Some(format!("data:{mime};base64,{}", STANDARD.encode(bytes)))
}

/// The bytes inside a `data:` URI.
fn uri_bytes(uri: &str) -> Option<Vec<u8>> {
    let (head, body) = uri.split_once(',')?;
    head.ends_with(";base64").then(|| STANDARD.decode(body).ok()).flatten()
}

/// The stored picture, or `fetch` asked once and its answer stored as PNG.
/// No answer is not stored: the sites are asked again the next time.
fn get_or_fetch(
    root: &Path,
    kind: Kind,
    brand: &str,
    model: &str,
    fetch: impl FnOnce() -> Lookup,
) -> Option<String> {
    let id = key(kind, brand, model);
    if id.is_empty() || id.ends_with('/') {
        return None;
    }
    {
        let _guard = LOCK.lock().ok()?;
        let mut index = load(root);
        if let Some(entry) = index.entries(kind).get(&id).cloned() {
            if let Ok(png) = std::fs::read(root.join(&entry.file)) {
                if kind == Kind::Product && !entry.cleaned {
                    let png = clean_png(&png).unwrap_or(png);
                    let _ = std::fs::write(root.join(&entry.file), &png);
                    index.entries(kind).insert(id, Entry { cleaned: true, ..entry });
                    save(root, &index);
                    return Some(png_uri(&png));
                }
                return Some(png_uri(&png));
            }
        }
        if index.misses.get(&id).is_some_and(|&when| crate::ms_since(when, now_ms()) < RETRY_MISS_AFTER_MS) {
            return None;
        }
    }

    // The network is asked without holding the lock.
    let png = fetch()
        .ok()?
        .and_then(|uri| uri_bytes(&uri))
        .and_then(|bytes| to_png(&bytes, kind.max_side()))
        .map(|png| if kind == Kind::Product { clean_png(&png).unwrap_or(png) } else { png });

    let _guard = LOCK.lock().ok()?;
    let mut index = load(root);
    let Some(png) = png else {
        index.misses.insert(id, now_ms());
        let _ = std::fs::create_dir_all(root);
        save(root, &index);
        return None;
    };
    let file = format!("{}/{}.png", kind.folder(), id.replace('/', "__"));
    let path = root.join(&file);
    std::fs::create_dir_all(path.parent()?).ok()?;
    std::fs::write(&path, &png).ok()?;
    index.misses.remove(&id);
    index.entries(kind).insert(
        id,
        Entry {
            brand: brand.trim().to_string(),
            model: model.trim().to_string(),
            file,
            fetched_ms: now_ms(),
            cleaned: kind == Kind::Product,
        },
    );
    save(root, &index);
    Some(png_uri(&png))
}

/// One product of the database bundled with the app. Its pictures stay on
/// the maker's site (`image`) and are fetched the first time a card needs
/// them; only the user's own cut-outs ship with the app (`file`).
#[derive(Debug, Deserialize)]
struct Bundled {
    brand: String,
    name: String,
    /// A picture among the app's assets; wins over `image`.
    #[serde(default)]
    file: Option<String>,
    /// The picture's address on the maker's site.
    #[serde(default)]
    image: Option<String>,
    /// The same product in each colour the store shows, when two or more.
    #[serde(default)]
    colors: Vec<BundledColour>,
    /// Battery life the maker states, in hours of use, when it is known from
    /// the maker's own specifications. Optional: never guessed.
    #[serde(default, rename = "ratedHours")]
    rated_hours: Option<f32>,
}

#[derive(Debug, Deserialize)]
struct BundledColour {
    name: String,
    #[serde(default)]
    file: Option<String>,
    #[serde(default)]
    image: Option<String>,
}

/// Where a catalogue picture comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Picture {
    /// A path among the app's assets.
    Asset(String),
    /// An https address on the maker's site, and the name it is cached under.
    Remote { url: String, cache_as: String },
}

fn picture(file: &Option<String>, image: &Option<String>, cache_as: String) -> Option<Picture> {
    if let Some(file) = file.as_ref().filter(|f| !f.is_empty()) {
        return Some(Picture::Asset(file.clone()));
    }
    image
        .as_ref()
        .filter(|url| url.starts_with("https://"))
        .map(|url| Picture::Remote { url: url.clone(), cache_as })
}

fn bundled_index() -> &'static [Bundled] {
    static INDEX: std::sync::OnceLock<Vec<Bundled>> = std::sync::OnceLock::new();
    INDEX.get_or_init(|| serde_json::from_str(include_str!("../../public/product-images.json")).unwrap_or_default())
}

/// The catalogue key a card's brand is filed under in the bundled database.
fn bundled_brand(brand: &str) -> String {
    match crate::images::brand_key(brand).as_str() {
        "anker" => "soundcore".into(),
        "logitechg" => "logitech".into(),
        other => other.to_string(),
    }
}

fn name_words(text: &str) -> Vec<String> {
    text.to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// Words that say nothing about which model it is.
const NEUTRAL_WORDS: &[&str] = &[
    "wireless", "gaming", "the", "for", "with", "and", "new", "mouse", "mice", "headset", "keyboard", "device",
    "earbuds", "headphones", "controller", "speaker", "black", "white", "usb", "bluetooth", "rgb",
];

/// The bundled picture (its path among the app's assets) for this model:
/// every word that tells the model apart must be in the product's name, in
/// the same order where they sit together, with the fewest words besides.
/// The maker's stated battery life for a model, when the database has it.
pub fn bundled_rated_hours(brand: &str, model: &str) -> Option<f32> {
    bundled_entry(brand, model)
        .and_then(|entry| entry.rated_hours)
        .filter(|hours| *hours > 0.0)
}

fn bundled_entry(brand: &str, model: &str) -> Option<&'static Bundled> {
    let brand_key = bundled_brand(brand);
    let brand_words = name_words(brand);
    let neutral = |w: &String| NEUTRAL_WORDS.contains(&w.as_str()) || brand_words.contains(w) || *w == brand_key;
    let tokens: Vec<String> = name_words(model).into_iter().filter(|w| !neutral(w)).collect();
    // "2" or "x" alone would match anything.
    if !tokens.iter().any(|t| t.len() >= 2 && t.chars().any(|c| c.is_ascii_alphabetic())) {
        return None;
    }
    bundled_index()
        .iter()
        .filter(|entry| entry.brand == brand_key)
        .filter_map(|entry| {
            let words = name_words(&entry.name);
            if !tokens.iter().all(|t| words.contains(t)) {
                return None;
            }
            let apart = tokens
                .windows(2)
                .filter(|pair| !words.windows(2).any(|w| w[0] == pair[0] && w[1] == pair[1]))
                .count();
            let extra = words.iter().filter(|w| !tokens.contains(w) && !neutral(w)).count();
            Some(((apart, extra, entry.name.len()), entry))
        })
        .min_by_key(|(cost, _)| *cost)
        .map(|(_, entry)| entry)
}

/// The catalogue picture for this model.
pub fn bundled_picture(brand: &str, model: &str) -> Option<Picture> {
    let entry = bundled_entry(brand, model)?;
    picture(&entry.file, &entry.image, format!("catalog {}", entry.name))
}

/// The colours this model comes in, each with its picture; empty when the
/// store shows one colour only.
pub fn bundled_colours(brand: &str, model: &str) -> Vec<(String, Picture)> {
    bundled_entry(brand, model)
        .map(|entry| {
            entry
                .colors
                .iter()
                .filter_map(|c| {
                    let found = picture(&c.file, &c.image, format!("catalog {} {}", entry.name, c.name))?;
                    Some((c.name.clone(), found))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// A catalogue picture from the maker's site, as a PNG data URI: fetched
/// once, its light backdrop cut away, then kept in the picture database.
pub fn catalog_download(brand: &str, cache_as: &str, url: &str) -> Option<String> {
    get_or_fetch(&default_root()?, Kind::Product, brand, cache_as, || crate::images::download(url))
}

/// A product picture for this brand and model, as a PNG data URI.
pub fn product(brand: &str, model: &str) -> Option<String> {
    crate::images::searchable_query(brand, model)?;
    get_or_fetch(&default_root()?, Kind::Product, brand, model, || crate::images::lookup(brand, model))
}

/// A brand mark for a brand with none bundled, as a PNG data URI.
pub fn logo(brand: &str) -> Option<String> {
    get_or_fetch(&default_root()?, Kind::Logo, brand, "", || crate::images::lookup_logo(brand))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn jpeg(width: u32, height: u32) -> Vec<u8> {
        let picture = image::RgbImage::from_pixel(width, height, image::Rgb([200, 40, 40]));
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(picture).write_to(&mut out, image::ImageFormat::Jpeg).unwrap();
        out.into_inner()
    }

    fn temp_root(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("battery-hub-image-db-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        root
    }

    #[test]
    fn bundled_pictures_are_png_or_webp_and_nothing_else() {
        assert!(bundled_uri(b"\x89PNG\r\n\x1a\nrest").unwrap().starts_with("data:image/png;base64,"));
        assert!(bundled_uri(b"RIFF\x10\0\0\0WEBPVP8L").unwrap().starts_with("data:image/webp;base64,"));
        assert_eq!(bundled_uri(b"<!doctype html><html>"), None, "a missing asset is index.html");
        assert_eq!(bundled_uri(b"RIFF"), None);
    }

    #[test]
    fn bundled_database_is_consistent_and_matches_by_model_words() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../public");
        assert!(!bundled_index().is_empty());
        // Every picture is a bundled WebP that exists, or an https address.
        let check = |file: &Option<String>, image: &Option<String>, what: &str| match picture(file, image, String::new()) {
            Some(Picture::Asset(path)) => {
                assert!(path.starts_with("/products/") && path.ends_with(".webp"), "{path}");
                let bytes = std::fs::read(root.join(path.trim_start_matches('/'))).unwrap();
                assert!(bundled_uri(&bytes).is_some_and(|uri| uri.starts_with("data:image/webp;")), "{path} is not a WebP");
            }
            Some(Picture::Remote { url, .. }) => assert!(url.starts_with("https://"), "{url}"),
            None => panic!("{what} has no picture"),
        };
        for entry in bundled_index() {
            check(&entry.file, &entry.image, &entry.name);
            for colour in &entry.colors {
                check(&colour.file, &colour.image, &format!("{} {}", entry.name, colour.name));
                assert!(!colour.name.is_empty());
            }
        }
        let cloud = bundled_picture("HyperX", "HyperX Cloud Alpha Wireless");
        assert!(matches!(&cloud, Some(Picture::Asset(p)) if p.contains("cloud-alpha")) || matches!(&cloud, Some(Picture::Remote { cache_as, .. }) if cache_as.to_lowercase().contains("cloud alpha")), "{cloud:?}");
        assert_eq!(bundled_picture("Corsair", "Corsair Wireless Headset"), None, "a generic name finds nothing");
        assert_eq!(bundled_picture("Razer", "Razer Wireless Device"), None);
    }

    /// Every model name the readers produce, against the bundled database.
    #[test]
    #[ignore]
    fn bundled_matches_report() {
        for (brand, model) in [
            ("Razer", "Razer BlackShark V2 HyperSpeed"), ("Razer", "Razer Viper V3 Pro"), ("Razer", "Razer DeathAdder V3 HyperSpeed"),
            ("Logitech", "PRO X2 SUPERSTRIKE"), ("Logitech", "Logitech G PRO X 2"), ("Logitech", "Logitech G733"), ("Logitech", "Logitech G535"),
            ("Logitech", "Logitech ASTRO A50"), ("Logitech", "Logitech G522 LIGHTSPEED"), ("Logitech", "G502 X PLUS"), ("Logitech", "G305"),
            ("Ajazz", "Ajazz AJ159 Apex"), ("Soundcore", "Select 4 Go"), ("soundcore", "soundcore Liberty 4 NC"),
            ("SteelSeries", "SteelSeries Arctis Nova 7"), ("SteelSeries", "SteelSeries Arctis Nova Pro Wireless"), ("SteelSeries", "SteelSeries Arctis 7+"),
            ("SteelSeries", "SteelSeries Arctis GameBuds"), ("SteelSeries", "Aerox 5 Wireless"),
            ("Corsair", "Corsair Virtuoso"), ("Corsair", "M75 Wireless"), ("HyperX", "HyperX Cloud Alpha Wireless"), ("HyperX", "HyperX Cloud II Wireless"),
            ("HyperX", "HyperX Cloud Flight Wireless"), ("Audeze", "Audeze Maxwell"), ("Audeze", "Audeze Maxwell 2"), ("MCHOSE", "MCHOSE X9"),
            ("Pulsar", "X2H Mini"), ("Attack Shark", "X11"), ("Lamzu", "Maya X"), ("Glorious", "Model O 2 Wireless"), ("Keychron", "K2 HE"),
            ("Turtle Beach", "Stealth Pro"), ("Corsair", "Corsair Wireless Headset"),
        ] {
            println!("{brand:12} {model:40} {:?}", bundled_picture(brand, model));
        }
    }

    #[test]
    fn anything_becomes_a_bounded_png() {
        let png = to_png(&jpeg(1600, 400), 800).unwrap();
        assert!(png.starts_with(&[0x89, b'P', b'N', b'G']));
        let back = image::load_from_memory(&png).unwrap();
        assert_eq!((back.width(), back.height()), (800, 200));
        let small = image::load_from_memory(&to_png(&jpeg(100, 50), 800).unwrap()).unwrap();
        assert_eq!((small.width(), small.height()), (100, 50), "never scaled up");
        assert!(to_png(b"not a picture", 800).is_none());
        // Over the decode limit: refused before any big allocation.
        let mut wide = std::io::Cursor::new(Vec::new());
        image::RgbImage::new(MAX_DECODE_SIDE + 1, 1).write_to(&mut wide, image::ImageFormat::Png).unwrap();
        assert!(to_png(&wide.into_inner(), 800).is_none());
    }

    fn png_of(picture: image::RgbaImage) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(picture)
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    /// A dark 40x20 product with a white window in it, on 100x100 white.
    fn product_on_white() -> image::RgbaImage {
        image::RgbaImage::from_fn(100, 100, |x, y| {
            let body = (30..70).contains(&x) && (40..60).contains(&y);
            let window = (45..55).contains(&x) && (45..55).contains(&y);
            if body && !window {
                image::Rgba([30, 30, 30, 255])
            } else {
                image::Rgba([250, 250, 250, 255])
            }
        })
    }

    #[test]
    fn a_light_background_is_taken_out_and_trimmed() {
        let clean = image::load_from_memory(&clean_png(&png_of(product_on_white())).unwrap())
            .unwrap()
            .to_rgba8();
        assert_eq!(
            clean.dimensions(),
            (40 + 2 * TRIM_PADDING, 20 + 2 * TRIM_PADDING)
        );
        assert_eq!(clean.get_pixel(0, 0).0[3], 0, "background is transparent");
        let centre = clean.get_pixel(clean.width() / 2, clean.height() / 2);
        assert_eq!(
            centre.0,
            [250, 250, 250, 255],
            "light inside the product stays"
        );
    }

    #[test]
    fn a_highlight_near_white_survives_when_it_touches_the_backdrop() {
        // A white product (240) touching the edge of a pure white backdrop.
        let picture = image::RgbaImage::from_fn(100, 100, |x, y| {
            if (0..60).contains(&x) && (40..60).contains(&y) {
                image::Rgba([240, 240, 240, 255])
            } else {
                image::Rgba([255, 255, 255, 255])
            }
        });
        let clean = image::load_from_memory(&clean_png(&png_of(picture)).unwrap()).unwrap().to_rgba8();
        assert_eq!(clean.get_pixel(1, clean.height() / 2).0[3], 255, "the product's edge stays");
    }

    #[test]
    fn a_real_backdrop_or_an_all_white_picture_is_left_alone() {
        let photo = image::RgbaImage::from_pixel(50, 50, image::Rgba([90, 120, 60, 255]));
        assert_eq!(
            image::load_from_memory(&clean_png(&png_of(photo)).unwrap())
                .unwrap()
                .width(),
            50
        );
        let blank = image::RgbaImage::from_pixel(50, 50, image::Rgba([255, 255, 255, 255]));
        let kept = image::load_from_memory(&clean_png(&png_of(blank)).unwrap())
            .unwrap()
            .to_rgba8();
        assert_eq!(kept.get_pixel(0, 0).0[3], 255);
        // A white frame around nothing: there is nothing to trim to.
        let frame = image::RgbaImage::from_fn(50, 50, |x, y| {
            let edge = x == 0 || y == 0 || x == 49 || y == 49;
            image::Rgba([255, 255, 255, if edge { 255 } else { 0 }])
        });
        assert_eq!(cut_out(image::DynamicImage::ImageRgba8(frame.clone())).to_rgba8(), frame);
    }

    #[test]
    fn a_picture_stored_before_cleaning_is_cleaned_once() {
        let root = temp_root("clean");
        let file = "products/acme__mouse.png";
        std::fs::create_dir_all(root.join("products")).unwrap();
        std::fs::write(root.join(file), png_of(product_on_white())).unwrap();
        let mut index = Index::default();
        index.products.insert(
            "acme/mouse".into(),
            Entry {
                brand: "Acme".into(),
                model: "Mouse".into(),
                file: file.into(),
                fetched_ms: 0,
                cleaned: false,
            },
        );
        save(&root, &index);
        assert!(get_or_fetch(&root, Kind::Product, "Acme", "Mouse", || Ok(None)).is_some());
        assert!(load(&root).products["acme/mouse"].cleaned);
        let stored = image::load_from_memory(&std::fs::read(root.join(file)).unwrap()).unwrap();
        assert_eq!(stored.width(), 40 + 2 * TRIM_PADDING);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn stored_once_then_served_from_disk() {
        let root = temp_root("store");
        let calls = Cell::new(0);
        let fetch = || {
            calls.set(calls.get() + 1);
            Ok(Some(format!("data:image/jpeg;base64,{}", STANDARD.encode(jpeg(1000, 1000)))))
        };
        let first = get_or_fetch(&root, Kind::Product, "SteelSeries", "Arctis Nova 7", fetch).unwrap();
        assert!(first.starts_with("data:image/png;base64,"));
        let again = get_or_fetch(&root, Kind::Product, "steelseries", "ARCTIS  nova 7", || {
            calls.set(calls.get() + 1);
            Ok(None)
        });
        assert_eq!(again.as_deref(), Some(first.as_str()), "same key, read from disk");
        assert_eq!(calls.get(), 1);
        let index = load(&root);
        let entry = &index.products["steelseries/arctis-nova-7"];
        assert_eq!(entry.file, "products/steelseries__arctis-nova-7.png");
        assert!(root.join(&entry.file).exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_miss_is_not_searched_again_for_a_week() {
        let root = temp_root("miss");
        let calls = Cell::new(0);
        let none = || {
            calls.set(calls.get() + 1);
            Ok(None)
        };
        // Without a network nothing is known, so nothing is remembered.
        assert!(get_or_fetch(&root, Kind::Logo, "NuPhy", "", || Err(crate::images::Unreached)).is_none());
        assert!(get_or_fetch(&root, Kind::Logo, "NuPhy", "", none).is_none());
        assert!(get_or_fetch(&root, Kind::Logo, "NuPhy", "", none).is_none());
        assert_eq!(calls.get(), 1);
        let mut index = load(&root);
        index.misses.insert("nuphy".into(), now_ms() - RETRY_MISS_AFTER_MS - 1);
        save(&root, &index);
        assert!(get_or_fetch(&root, Kind::Logo, "NuPhy", "", none).is_none());
        assert_eq!(calls.get(), 2, "asked again once the week is over");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Fetches real pictures into a scratch database.
    #[test]
    #[ignore]
    fn database_live() {
        let root = temp_root("live");
        for (brand, model) in [("Ajazz", "Ajazz AJ159 Apex"), ("SteelSeries", "SteelSeries Arctis Nova 7"), ("HyperX", "HyperX Cloud Alpha Wireless")] {
            let found = get_or_fetch(&root, Kind::Product, brand, model, || crate::images::lookup(brand, model));
            println!("{brand:12} {model:30} {}", found.map_or("-".into(), |u| format!("{} chars", u.len())));
        }
        println!("{}", std::fs::read_to_string(root.join("index.json")).unwrap());
        for entry in std::fs::read_dir(root.join("products")).unwrap() {
            let path = entry.unwrap().path();
            let picture = image::open(&path).unwrap();
            println!("{} {}x{}", path.display(), picture.width(), picture.height());
        }
    }
}
