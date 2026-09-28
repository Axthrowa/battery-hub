//! One product picture per brand and model, fetched when the card has none.
//!
//! Wikimedia Commons is searched first, then a Wikipedia article found by
//! search, then Openverse. The bytes are checked before they are kept.
// Copyright (c) 2026 AxthrowA. All rights reserved.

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

fn https_image(value: Option<&str>) -> Option<String> {
    let url = value?;
    if url.starts_with("https://") {
        Some(url.to_string())
    } else {
        None
    }
}

fn commons_candidates(client: &reqwest::blocking::Client, query: &str) -> Vec<String> {
    let Ok(url) = reqwest::Url::parse_with_params(
        "https://commons.wikimedia.org/w/api.php",
        &[
            ("action", "query"),
            ("format", "json"),
            ("generator", "search"),
            ("gsrsearch", query),
            ("gsrnamespace", "6"),
            ("gsrlimit", "6"),
            ("prop", "imageinfo"),
            ("iiprop", "url|mime"),
            ("iiurlwidth", "800"),
        ],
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
    let Some(pages) = body
        .pointer("/query/pages")
        .and_then(|value| value.as_object())
    else {
        return Vec::new();
    };
    let mut urls = Vec::new();
    for page in pages.values() {
        let Some(info) = page
            .get("imageinfo")
            .and_then(|value| value.as_array())
            .and_then(|items| items.first())
        else {
            continue;
        };
        let mime = info
            .get("mime")
            .and_then(|value| value.as_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !matches!(
            mime.as_str(),
            "image/jpeg" | "image/png" | "image/webp" | ""
        ) {
            continue;
        }
        if let Some(found) = https_image(info.get("thumburl").and_then(|value| value.as_str()))
            .or_else(|| https_image(info.get("url").and_then(|value| value.as_str())))
        {
            urls.push(found);
        }
    }
    urls
}

fn wikipedia_candidates(client: &reqwest::blocking::Client, query: &str) -> Vec<String> {
    let Ok(url) = reqwest::Url::parse_with_params(
        "https://en.wikipedia.org/w/api.php",
        &[
            ("action", "query"),
            ("format", "json"),
            ("list", "search"),
            ("srsearch", query),
            ("srlimit", "3"),
        ],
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
    let Some(hits) = body.pointer("/query/search").and_then(|value| value.as_array()) else {
        return Vec::new();
    };
    let mut urls = Vec::new();
    for hit in hits {
        let Some(title) = hit.get("title").and_then(|value| value.as_str()) else {
            continue;
        };
        urls.extend(summary_thumbnail(client, title));
    }
    urls
}

fn summary_thumbnail(client: &reqwest::blocking::Client, title: &str) -> Vec<String> {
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
        segments.push(title);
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
    if body.get("type").and_then(|value| value.as_str()) == Some("disambiguation") {
        return Vec::new();
    }
    https_image(
        body.get("thumbnail")
            .and_then(|thumb| thumb.get("source"))
            .and_then(|source| source.as_str()),
    )
    .into_iter()
    .collect()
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

fn client() -> Option<reqwest::blocking::Client> {
    reqwest::blocking::Client::builder()
        .user_agent("BatteryHub/0.3.6 (desktop battery monitor; device image lookup)")
        .timeout(std::time::Duration::from_secs(12))
        .build()
        .ok()
}

fn first_image(client: &reqwest::blocking::Client, urls: Vec<String>) -> Option<String> {
    for url in urls {
        if let Some(uri) = download_image(client, &url) {
            return Some(uri);
        }
    }
    None
}

pub fn lookup(brand: &str, model: &str) -> Option<String> {
    let query = searchable_query(brand, model)?;
    let client = client()?;
    if let Some(uri) = first_image(&client, commons_candidates(&client, &query)) {
        return Some(uri);
    }
    if let Some(uri) = first_image(&client, wikipedia_candidates(&client, &query)) {
        return Some(uri);
    }
    first_image(&client, openverse_candidates(&client, &query))
}

/// A mark for a brand that is not in the bundled logo set.
pub fn lookup_logo(brand: &str) -> Option<String> {
    let brand = brand.trim();
    if brand.chars().count() < 2 {
        return None;
    }
    let query = format!("{brand} logo");
    let client = client()?;
    let mut urls = commons_candidates(&client, &query);
    urls.extend(wikipedia_candidates(&client, &query));
    first_image(&client, urls)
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
