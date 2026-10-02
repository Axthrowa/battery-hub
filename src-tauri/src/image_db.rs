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
use std::time::{SystemTime, UNIX_EPOCH};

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

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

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
    let base = std::env::var_os("LOCALAPPDATA").or_else(|| std::env::var_os("APPDATA"))?;
    Some(PathBuf::from(base).join("Battery Hub").join("images"))
}

fn load(root: &Path) -> Index {
    std::fs::read(root.join("index.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn save(root: &Path, index: &Index) {
    let Ok(json) = serde_json::to_vec_pretty(index) else { return };
    let tmp = root.join("index.json.tmp");
    if std::fs::write(&tmp, json).is_ok() {
        let _ = std::fs::rename(&tmp, root.join("index.json"));
    }
}

/// Any JPEG, PNG or WebP, scaled to fit `max_side` (never up), as PNG.
pub fn to_png(bytes: &[u8], max_side: u32) -> Option<Vec<u8>> {
    let mut picture = image::load_from_memory(bytes).ok()?;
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

/// The bytes inside a `data:` URI.
fn uri_bytes(uri: &str) -> Option<Vec<u8>> {
    let (head, body) = uri.split_once(',')?;
    head.ends_with(";base64").then(|| STANDARD.decode(body).ok()).flatten()
}

/// The stored picture, or `fetch` asked once and its answer stored as PNG.
fn get_or_fetch(
    root: &Path,
    kind: Kind,
    brand: &str,
    model: &str,
    fetch: impl FnOnce() -> Option<String>,
) -> Option<String> {
    let id = key(kind, brand, model);
    if id.is_empty() || id.ends_with('/') {
        return None;
    }
    {
        let _guard = LOCK.lock().ok()?;
        let mut index = load(root);
        if let Some(entry) = index.entries(kind).get(&id) {
            if let Ok(png) = std::fs::read(root.join(&entry.file)) {
                return Some(png_uri(&png));
            }
        }
        if index.misses.get(&id).is_some_and(|&when| now_ms().saturating_sub(when) < RETRY_MISS_AFTER_MS) {
            return None;
        }
    }

    // The network is asked without holding the lock.
    let png = fetch().and_then(|uri| uri_bytes(&uri)).and_then(|bytes| to_png(&bytes, kind.max_side()));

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
        Entry { brand: brand.trim().to_string(), model: model.trim().to_string(), file, fetched_ms: now_ms() },
    );
    save(root, &index);
    Some(png_uri(&png))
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
    fn anything_becomes_a_bounded_png() {
        let png = to_png(&jpeg(1600, 400), 800).unwrap();
        assert!(png.starts_with(&[0x89, b'P', b'N', b'G']));
        let back = image::load_from_memory(&png).unwrap();
        assert_eq!((back.width(), back.height()), (800, 200));
        let small = image::load_from_memory(&to_png(&jpeg(100, 50), 800).unwrap()).unwrap();
        assert_eq!((small.width(), small.height()), (100, 50), "never scaled up");
        assert!(to_png(b"not a picture", 800).is_none());
    }

    #[test]
    fn stored_once_then_served_from_disk() {
        let root = temp_root("store");
        let calls = Cell::new(0);
        let fetch = || {
            calls.set(calls.get() + 1);
            Some(format!("data:image/jpeg;base64,{}", STANDARD.encode(jpeg(1000, 1000))))
        };
        let first = get_or_fetch(&root, Kind::Product, "SteelSeries", "Arctis Nova 7", fetch).unwrap();
        assert!(first.starts_with("data:image/png;base64,"));
        let again = get_or_fetch(&root, Kind::Product, "steelseries", "ARCTIS  nova 7", || {
            calls.set(calls.get() + 1);
            None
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
            None
        };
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
