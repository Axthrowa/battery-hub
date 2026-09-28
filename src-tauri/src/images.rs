//! One product picture per brand and model, fetched when the card has none.
//!
//! The picture has to come from that brand's own site. A search that does not
//! match the model, or a host that is not the brand's, is dropped.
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
        .user_agent("BatteryHub/0.3.12 (desktop battery monitor; device image lookup)")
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

fn model_tokens(model: &str) -> Vec<String> {
    model
        .to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .filter(|word| word.len() >= 2 || word.chars().all(|c| c.is_ascii_digit()))
        .filter(|word| {
            !matches!(
                *word,
                "device" | "mouse" | "keyboard" | "headset" | "speaker" | "gamepad" | "wireless"
                    | "bluetooth"
            )
        })
        .map(str::to_string)
        .collect()
}

fn covers_model(text: &str, tokens: &[String]) -> bool {
    if tokens.is_empty() {
        return false;
    }
    let text = text.to_ascii_lowercase();
    tokens.iter().all(|token| text.contains(token.as_str()))
}

fn host_allowed(url: &str, suffixes: &[&str]) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return false;
    };
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let host = host.to_ascii_lowercase();
    suffixes.iter().any(|suffix| host == *suffix || host.ends_with(&format!(".{suffix}")))
}

fn read_text(response: reqwest::blocking::Response) -> Option<String> {
    use std::io::Read;
    if !response.status().is_success() {
        return None;
    }
    let mut bytes = Vec::new();
    let mut chunk = [0_u8; 8192];
    let mut response = response;
    loop {
        let read = response.read(&mut chunk).ok()?;
        if read == 0 {
            break;
        }
        if bytes.len() + read > 2_500_000 {
            break;
        }
        bytes.extend_from_slice(&chunk[..read]);
    }
    String::from_utf8(bytes).ok()
}

fn get_text(client: &reqwest::blocking::Client, url: &str, referer: Option<&str>) -> Option<String> {
    let mut request = client.get(url);
    if let Some(referer) = referer {
        request = request.header(reqwest::header::REFERER, referer);
    }
    read_text(request.send().ok()?)
}

fn razer_image(client: &reqwest::blocking::Client, model: &str) -> Option<String> {
    let home = get_text(client, "https://www.razer.com/", None)?;
    let api_key = between(&home, "\"algoliaApiKey\":\"", '"')?;
    let app_id = between(&home, "\"algoliaApplicationId\":\"", '"')?;
    let site = between(&home, "data-site=\"", '"')?;
    let tokens = model_tokens(model);
    let endpoint = format!(
        "https://{app_id}-dsn.algolia.net/1/indexes/{site}AlgoliaProductIndex/query"
    );
    let response = client
        .post(endpoint)
        .header(reqwest::header::REFERER, "https://www.razer.com/")
        .header("X-Algolia-Application-Id", app_id)
        .header("X-Algolia-API-Key", api_key)
        .json(&serde_json::json!({ "query": model, "hitsPerPage": 8 }))
        .send()
        .ok()?;
    let body: serde_json::Value = response.json().ok()?;
    let hits = body.get("hits")?.as_array()?;
    let page = hits.iter().find_map(|hit| {
        let name = hit.get("Name_en_us")?.as_str()?;
        let path = hit.get("Url_en_us")?.as_str()?;
        if !covers_model(name, &tokens) || !path.starts_with('/') {
            return None;
        }
        Some(format!("https://www.razer.com{path}"))
    })?;
    let html = get_text(client, &page, Some("https://www.razer.com/"))?;
    let image = between(&html, "property=\"og:image\" content=\"", '"')?;
    let image = image.replace("&amp;", "&");
    if image.contains("logo") || !host_allowed(&image, &["razerzone.com", "phoenix.razer.com", "razer.com"]) {
        return None;
    }
    download_image(client, &image)
}

fn logitech_asset_score(path: &str, tokens: &[String]) -> i32 {
    let lower = path.to_ascii_lowercase();
    if !covers_model(&lower, tokens) {
        return -1;
    }
    if lower.ends_with(".mp4") || lower.contains("banner") || lower.contains("thumbnail") {
        return -1;
    }
    let mut score = 1;
    if lower.contains("gallery") {
        score += 12;
    }
    if lower.contains("profile") || lower.contains("top-angle") {
        score += 4;
    }
    if lower.contains("lifestyle") || lower.contains("in-the-box") || lower.contains("bottom") || lower.contains("feature") {
        score -= 16;
    }
    if lower.ends_with(".png") {
        score += 2;
    }
    score
}

fn logitech_image(client: &reqwest::blocking::Client, model: &str) -> Option<String> {
    let tokens = model_tokens(model);
    let sitemap = get_text(client, "https://www.logitechg.com/sitemap.xml", None)?;
    let mut pages: Vec<&str> = sitemap
        .split("<loc>")
        .filter_map(|part| part.split("</loc>").next())
        .filter(|url| url.contains("/shop/p/") && covers_model(url, &tokens))
        .collect();
    pages.sort_by_key(|url| (url.contains("refurb"), url.len()));
    let page = *pages.first()?;
    let html = get_text(client, page, Some("https://www.logitechg.com/"))?;
    let mut best: Option<(i32, String)> = None;
    for part in html.split("content/dam/") {
        let end = part
            .find(|c: char| c == '"' || c == '\\' || c == ',' || c == ' ' || c == ')')
            .unwrap_or(part.len());
        let path = format!("content/dam/{}", &part[..end]);
        let score = logitech_asset_score(&path, &tokens);
        if score <= 0 {
            continue;
        }
        if best.as_ref().is_none_or(|(current, _)| score > *current) {
            best = Some((score, path));
        }
    }
    let (_, path) = best?;
    let image = format!(
        "https://resource.logitechg.com/w_1000,c_limit,q_auto,f_auto/d_transparent.gif/{path}"
    );
    if !host_allowed(&image, &["logitechg.com", "logitech.com"]) {
        return None;
    }
    download_image(client, &image)
}

fn soundcore_image(client: &reqwest::blocking::Client, model: &str) -> Option<String> {
    let tokens = model_tokens(model);
    let url = reqwest::Url::parse_with_params("https://www.soundcore.com/search", &[("q", model)]).ok()?;
    let html = get_text(client, url.as_str(), Some("https://www.soundcore.com/"))?;
    let mut best: Option<(usize, String)> = None;
    for (title, image) in soundcore_pictures(&html) {
        if !covers_model(&title, &tokens) {
            continue;
        }
        if !host_allowed(&image, &["shopify.com", "shopifycdn.com", "soundcore.com"]) {
            continue;
        }
        let extra = title.len();
        if best.as_ref().is_none_or(|(current, _)| extra < *current) {
            best = Some((extra, image));
        }
    }
    download_image(client, &best?.1)
}

fn soundcore_pictures(html: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let marker = "\"title\":\"";
    let mut rest = html;
    while let Some(start) = rest.find(marker) {
        rest = &rest[start + marker.len()..];
        let Some(title_end) = rest.find('"') else { break };
        let title = rest[..title_end].to_string();
        let Some(image_at) = rest.find("\"imageUrl\":\"") else { break };
        let image_rest = &rest[image_at + "\"imageUrl\":\"".len()..];
        let Some(image_end) = image_rest.find('"') else { break };
        let image = image_rest[..image_end].replace("\\u0026", "&").replace("\\/", "/");
        if image.starts_with("https://") {
            found.push((title, image));
        }
        rest = image_rest;
    }
    found
}

fn between<'a>(text: &'a str, start: &str, end: char) -> Option<&'a str> {
    let rest = text.get(text.find(start)? + start.len()..)?;
    let stop = rest.find(end)?;
    Some(&rest[..stop])
}

pub fn lookup(brand: &str, model: &str) -> Option<String> {
    if searchable_query(brand, model).is_none() {
        return None;
    }
    let client = client()?;
    match brand.trim().to_ascii_lowercase().as_str() {
        "razer" => razer_image(&client, model),
        "logitech" | "logitech g" => logitech_image(&client, model),
        "soundcore" | "anker" => soundcore_image(&client, model),
        _ => None,
    }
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

    #[test]
    fn only_the_matching_model_on_the_brand_host_is_kept() {
        let tokens = model_tokens("PRO X2 SUPERSTRIKE");
        assert!(covers_model(
            "https://www.logitechg.com/en-us/shop/p/pro-x2-superstrike-mouse",
            &tokens
        ));
        assert!(!covers_model(
            "https://www.logitechg.com/en-us/shop/p/pro-x3-superstrike-mouse",
            &tokens
        ));
        let gallery = "content/dam/gaming/en/products/pro-x2-superstrike-pdp/pro-x2-superstrike-profile-angle-gallery-4.png";
        let banner = "content/dam/gaming/en/products/pro-x2-superstrike-pdp/editors-pick-banner.jpg";
        assert!(logitech_asset_score(gallery, &tokens) > logitech_asset_score(banner, &tokens));
        assert!(host_allowed(
            "https://assets3.razerzone.com/image.png",
            &["razerzone.com"]
        ));
        assert!(!host_allowed(
            "https://upload.wikimedia.org/wikipedia/commons/a.jpg",
            &["razerzone.com", "logitechg.com", "soundcore.com"]
        ));
        let page = r#"{"title":"Select 4 Go","price":"$34.99","tag":"","to":"/products/a31x1021","imageUrl":"https://cdn.shopify.com/s/files/select.png"}"#;
        let pictures = soundcore_pictures(page);
        assert_eq!(pictures.len(), 1);
        assert!(covers_model(&pictures[0].0, &model_tokens("Select 4 Go")));
    }
}
