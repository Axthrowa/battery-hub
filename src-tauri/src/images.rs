//! One product picture per brand and model, fetched when the card has none.
//!
//! Wikimedia's page summary is tried first. If that page has no usable
//! thumbnail, Openverse is asked for the same name. The bytes are checked
//! before they are kept: a file that is not a JPEG, PNG, or WebP, or that is
//! larger than a card picture needs to be, is dropped.

use base64::{engine::general_purpose::STANDARD, Engine as _};

const MAX_BYTES: usize = 1_500_000;

pub fn searchable_query(brand: &str, model: &str) -> Option<String> {
    let model = model.trim();
    let brand = brand.trim();
    if model.chars().count() < 3 {
        return None;
    }
    let lower = model.to_ascii_lowercase();
    const GENERIC: &[&str] = &[
        "device",
        "mouse",
        "keyboard",
        "headset",
        "speaker",
        "gamepad",
        "receiver",
        "usb",
        "hid",
        "unknown",
        "wireless",
        "bluetooth",
        "dongle",
    ];
    let words: Vec<&str> = lower
        .split_whitespace()
        .filter(|word| word.chars().count() >= 2)
        .collect();
    if words.is_empty() || words.iter().all(|word| GENERIC.contains(word)) {
        return None;
    }
    if brand.is_empty() || lower.contains(&brand.to_ascii_lowercase()) {
        Some(model.to_string())
    } else {
        Some(format!("{brand} {model}"))
    }
}

fn image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(&[0x89, 0x50, 0x4E, 0x47]) {
        Some("image/png")
    } else if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

fn data_uri(bytes: &[u8]) -> Option<String> {
    if bytes.is_empty() || bytes.len() > MAX_BYTES {
        return None;
    }
    let mime = image_mime(bytes)?;
    Some(format!("data:{mime};base64,{}", STANDARD.encode(bytes)))
}

fn title_matches(title: &str, query: &str) -> bool {
    let title = title.to_ascii_lowercase();
    query.split_whitespace().all(|word| {
        word.chars().count() < 3 || title.contains(&word.to_ascii_lowercase())
    })
}

fn wiki_candidates(client: &reqwest::blocking::Client, query: &str) -> Vec<String> {
    let title = query.split_whitespace().collect::<Vec<_>>().join("_");
    let Ok(mut url) = reqwest::Url::parse("https://en.wikipedia.org/api/rest_v1/page/summary/x")
    else {
        return Vec::new();
    };
    {
        let mut segments = match url.path_segments_mut() {
            Ok(segments) => segments,
            Err(()) => return Vec::new(),
        };
        segments.pop();
        segments.push(&title);
    }
    let Ok(response) = client.get(url).send() else {
        return Vec::new();
    };
    if !response.status().is_success() {
        return Vec::new();
    }
    let Ok(body) = response.json::<serde_json::Value>() else {
        return Vec::new();
    };
    let page_title = body.get("title").and_then(|value| value.as_str()).unwrap_or("");
    if !title_matches(page_title, query) {
        return Vec::new();
    }
    body.get("thumbnail")
        .and_then(|thumb| thumb.get("source"))
        .and_then(|source| source.as_str())
        .map(|source| vec![source.to_string()])
        .unwrap_or_default()
}

fn openverse_candidates(client: &reqwest::blocking::Client, query: &str) -> Vec<String> {
    let Ok(url) = reqwest::Url::parse_with_params(
        "https://api.openverse.org/v1/images/",
        &[("q", query), ("page_size", "8")],
    ) else {
        return Vec::new();
    };
    let Ok(response) = client.get(url).send() else {
        return Vec::new();
    };
    if !response.status().is_success() {
        return Vec::new();
    }
    let Ok(body) = response.json::<serde_json::Value>() else {
        return Vec::new();
    };
    let Some(results) = body.get("results").and_then(|value| value.as_array()) else {
        return Vec::new();
    };
    let mut urls = Vec::new();
    for result in results {
        let filetype = result
            .get("filetype")
            .and_then(|value| value.as_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !matches!(filetype.as_str(), "jpg" | "jpeg" | "png" | "webp" | "") {
            continue;
        }
        for key in ["thumbnail", "url"] {
            if let Some(found) = result.get(key).and_then(|value| value.as_str()) {
                if found.starts_with("https://") {
                    urls.push(found.to_string());
                }
            }
        }
    }
    urls
}

fn download_image(client: &reqwest::blocking::Client, url: &str) -> Option<String> {
    use std::io::Read;
    let mut response = client.get(url).send().ok()?;
    if !response.status().is_success() {
        return None;
    }
    if response.content_length().is_some_and(|len| len > MAX_BYTES as u64) {
        return None;
    }
    let mut bytes = Vec::new();
    let mut chunk = [0_u8; 8192];
    loop {
        let read = response.read(&mut chunk).ok()?;
        if read == 0 {
            break;
        }
        if bytes.len() + read > MAX_BYTES {
            return None;
        }
        bytes.extend_from_slice(&chunk[..read]);
    }
    data_uri(&bytes)
}

pub fn lookup(brand: &str, model: &str) -> Option<String> {
    let query = searchable_query(brand, model)?;
    let client = reqwest::blocking::Client::builder()
        .user_agent("BatteryHub/0.3.5 (desktop battery monitor; device image lookup)")
        .timeout(std::time::Duration::from_secs(12))
        .build()
        .ok()?;
    for url in wiki_candidates(&client, &query) {
        if let Some(uri) = download_image(&client, &url) {
            return Some(uri);
        }
    }
    for url in openverse_candidates(&client, &query) {
        if let Some(uri) = download_image(&client, &url) {
            return Some(uri);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generic_names_are_not_searched() {
        assert_eq!(
            searchable_query("Ajazz", "AJ159 Apex").as_deref(),
            Some("Ajazz AJ159 Apex")
        );
        assert!(searchable_query("", "USB Receiver").is_none());
        assert!(searchable_query("Generic", "mouse").is_none());
        assert!(searchable_query("Ajazz", "A").is_none());
    }

    #[test]
    fn only_real_image_bytes_become_a_data_uri() {
        assert!(data_uri(&[0xFF, 0xD8, 0xFF, 0x00]).unwrap().starts_with("data:image/jpeg"));
        assert!(data_uri(&[0x89, 0x50, 0x4E, 0x47, 0x0D]).unwrap().starts_with("data:image/png"));
        let mut webp = b"RIFF".to_vec();
        webp.extend_from_slice(&[0, 0, 0, 0]);
        webp.extend_from_slice(b"WEBP");
        assert!(data_uri(&webp).unwrap().starts_with("data:image/webp"));
        assert!(data_uri(b"not an image").is_none());
        assert!(data_uri(&vec![0xFF; MAX_BYTES + 1]).is_none());
    }
}
