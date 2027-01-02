//! One product picture per brand and model, fetched when the card has none.
//!
//! The picture has to come from that brand's own site. A search that does not
//! match the model, or a host that is not the brand's, is dropped.
// Copyright (c) 2026 AxthrowA. All rights reserved.

use std::cell::Cell;

use base64::{engine::general_purpose::STANDARD, Engine as _};
use reqwest::blocking::{RequestBuilder, Response};

const MAX_BYTES: usize = 1_500_000;
/// A search answer; the makers' are a few hundred kB at most.
const MAX_JSON_BYTES: usize = 5_000_000;
/// All of one picture's reading, close to the request timeout.
const IMAGE_TOTAL: std::time::Duration = std::time::Duration::from_secs(12);

pub fn searchable_query(brand: &str, model: &str) -> Option<String> {
    let model = model.trim();
    let brand = brand.trim();
    // A device without a name of its own is called by its address.
    if model.chars().count() < 3 || [brand, model].iter().any(|text| crate::public_id::holds_address(text)) {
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

/// No answer, so whether there is a picture is still not known: offline mode,
/// no network, or a site that is down.
#[derive(Debug)]
pub struct Unreached;

/// A picture as a data URI, or `None` when the sites answered and have none.
pub type Lookup = Result<Option<String>, Unreached>;

/// The client of one lookup, which notes when a site gave no answer.
struct Web {
    client: reqwest::blocking::Client,
    unreached: Cell<bool>,
}

impl Web {
    fn new() -> Result<Self, Unreached> {
        crate::net::allowed().map_err(|_| Unreached)?;
        let client = client_builder().build().map_err(|_| Unreached)?;
        Ok(Self { client, unreached: Cell::new(false) })
    }

    fn get(&self, url: impl reqwest::IntoUrl) -> RequestBuilder {
        self.client.get(url)
    }

    /// The answer, if it is a good one.
    fn send(&self, request: RequestBuilder) -> Option<Response> {
        let response = request.send().ok();
        let busy = |status: reqwest::StatusCode| status.is_server_error() || status == reqwest::StatusCode::TOO_MANY_REQUESTS;
        if response.as_ref().is_none_or(|response| busy(response.status())) {
            self.unreached.set(true);
        }
        response.filter(|response| response.status().is_success())
    }

    fn json(&self, request: RequestBuilder) -> Option<serde_json::Value> {
        let response = self.send(request)?;
        serde_json::from_slice(&self.body(response, MAX_JSON_BYTES)?).ok()
    }

    /// The whole body. One that breaks off or stalls is no answer; one that is
    /// too large is.
    fn body(&self, response: Response, max: usize) -> Option<Vec<u8>> {
        let declared = response.content_length();
        read_capped(response, declared, max, IMAGE_TOTAL)
            .map_err(|err| if err != TOO_LARGE { self.unreached.set(true) })
            .ok()
    }

    /// What a lookup found. Nothing found counts only if every site answered.
    fn outcome(&self, found: Option<String>) -> Lookup {
        if found.is_none() && self.unreached.get() {
            return Err(Unreached);
        }
        Ok(found)
    }
}

/// One picture from an address the product database names, as a data URI.
/// Only https, only when the network may be used, and no bigger than
/// `MAX_BYTES`.
pub fn download(url: &str) -> Lookup {
    if !url.starts_with("https://") {
        return Ok(None);
    }
    let web = Web::new()?;
    web.outcome(download_image(&web, url))
}

fn https_image(value: Option<&str>) -> Option<String> {
    let url = value?;
    if url.starts_with("https://") {
        Some(url.to_string())
    } else {
        None
    }
}

fn commons_candidates(client: &Web, query: &str) -> Vec<String> {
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
    let Some(body) = client.json(client.get(url)) else {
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

fn wikipedia_candidates(client: &Web, query: &str) -> Vec<String> {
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
    let Some(body) = client.json(client.get(url)) else {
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

fn summary_thumbnail(client: &Web, title: &str) -> Vec<String> {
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
    let Some(body) = client.json(client.get(url)) else {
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

const TOO_LARGE: &str = "file too large";

/// Reads `source` up to `max` bytes within `total`. The count is of the bytes
/// read, not of what the server says: `declared` (Content-Length) only refuses
/// early, and a missing or wrong one does not lift the cap. The request
/// timeout restarts on every read, so `total` is checked between reads; one
/// read can still last a whole timeout.
pub(crate) fn read_capped(mut source: impl std::io::Read, declared: Option<u64>, max: usize, total: std::time::Duration) -> Result<Vec<u8>, String> {
    if declared.is_some_and(|len| len > max as u64) {
        return Err(TOO_LARGE.into());
    }
    let started = std::time::Instant::now();
    let mut bytes = Vec::new();
    let mut chunk = [0_u8; 8192];
    loop {
        let read = match source.read(&mut chunk) {
            Ok(read) => read,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.to_string()),
        };
        if read == 0 {
            return Ok(bytes);
        }
        if bytes.len() + read > max {
            return Err(TOO_LARGE.into());
        }
        bytes.extend_from_slice(chunk.get(..read).unwrap_or_default());
        if started.elapsed() > total {
            return Err("took too long".into());
        }
    }
}

fn download_image(client: &Web, url: &str) -> Option<String> {
    let response = client.send(client.get(url))?;
    data_uri(&client.body(response, MAX_BYTES)?)
}

fn client_builder() -> reqwest::blocking::ClientBuilder {
    reqwest::blocking::Client::builder()
        .user_agent(concat!(
            "BatteryHub/",
            env!("CARGO_PKG_VERSION"),
            " (desktop battery monitor; device image lookup)"
        ))
        .timeout(std::time::Duration::from_secs(12))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if redirect_ok(attempt.previous(), attempt.url()) {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
}

/// The hosts of one maker, from what `razer_image`, `logitech_image` and the
/// catalogs accept: a hop between any two of them stays on the maker's site.
/// Never a shared image host (shopify, cloudinary, ctfassets): that would
/// open other people's sub-domains.
const MAKER_SITES: &[&[&str]] = &[
    &["logitechg.com", "logitech.com"],
    &["razer.com", "razerzone.com"],
    &["corsair.com"],
    &["steelseries.com"],
    &["turtlebeach.com"],
    &["soundcore.com"],
];

/// The URL's host without `www.`, or `None` for an address, a bare name or a
/// bare public suffix (`com`): nothing to compare a hop against.
fn site_of(url: &reqwest::Url) -> Option<String> {
    let host = url.domain()?.trim_end_matches('.');
    let host = host.strip_prefix("www.").unwrap_or(host);
    host.contains('.').then(|| host.to_string())
}

/// Whether a redirect may be followed: at most 5 hops, https, the same port,
/// and the same site as the first URL (not the previous hop, so a chain cannot
/// walk away one step at a time). Under a listed maker's hosts any other host
/// of that maker is the same site; elsewhere it is the first host without
/// `www.`, or a sub-domain of it.
fn redirect_ok(previous: &[reqwest::Url], next: &reqwest::Url) -> bool {
    let Some(first) = previous.first() else {
        return false;
    };
    if previous.len() > 5 || next.scheme() != "https" || first.port_or_known_default() != next.port_or_known_default() || next.domain().is_none() {
        return false;
    }
    let under = |roots: &[&str]| host_allowed(next.as_str(), roots);
    if let Some(maker) = MAKER_SITES.iter().find(|roots| host_allowed(first.as_str(), roots)) {
        return under(maker);
    }
    site_of(first).is_some_and(|site| under(&[&site]))
}

fn first_image(client: &Web, urls: Vec<String>) -> Option<String> {
    for url in urls {
        if let Some(uri) = download_image(client, &url) {
            return Some(uri);
        }
    }
    None
}

fn model_tokens(model: &str) -> Vec<String> {
    words(model)
        .into_iter()
        .filter(|word| word.len() >= 2 || word.chars().all(|c| c.is_ascii_digit()))
        .filter(|word| {
            !matches!(
                word.as_str(),
                "device" | "mouse" | "keyboard" | "headset" | "speaker" | "gamepad" | "wireless"
                    | "bluetooth"
            )
        })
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

fn read_text(client: &Web, response: Response) -> Option<String> {
    use std::io::Read;
    let mut bytes = Vec::new();
    let mut chunk = [0_u8; 8192];
    let mut response = response;
    loop {
        let read = response.read(&mut chunk).map_err(|_| client.unreached.set(true)).ok()?;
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

fn get_text(client: &Web, url: &str, referer: Option<&str>) -> Option<String> {
    let mut request = client.get(url);
    if let Some(referer) = referer {
        request = request.header(reqwest::header::REFERER, referer);
    }
    read_text(client, client.send(request)?)
}

fn razer_image(client: &Web, model: &str) -> Option<String> {
    let home = get_text(client, "https://www.razer.com/", None)?;
    let api_key = between(&home, "\"algoliaApiKey\":\"", '"')?;
    let app_id = between(&home, "\"algoliaApplicationId\":\"", '"')?;
    let site = between(&home, "data-site=\"", '"')?;
    let tokens = model_tokens(model);
    let endpoint = format!(
        "https://{app_id}-dsn.algolia.net/1/indexes/{site}AlgoliaProductIndex/query"
    );
    let search = client
        .client
        .post(endpoint)
        .header(reqwest::header::REFERER, "https://www.razer.com/")
        .header("X-Algolia-Application-Id", app_id)
        .header("X-Algolia-API-Key", api_key)
        .json(&serde_json::json!({ "query": model, "hitsPerPage": 8 }));
    let body = client.json(search)?;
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

fn logitech_image(client: &Web, model: &str) -> Option<String> {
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
            .find(['"', '\\', ',', ' ', ')'])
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

fn soundcore_image(client: &Web, model: &str) -> Option<String> {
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

/// Where a brand's own catalog can be searched.
enum Catalog {
    /// A Shopify store: its predictive search returns products with their
    /// featured image.
    Shopify(&'static str),
    /// A product sitemap; the best-matching page's `og:image` is the picture.
    Sitemap {
        url: &'static str,
        /// Only pages whose path contains this are products.
        page_path: &'static str,
        image_hosts: &'static [&'static str],
        /// Marks the plain product shots among a page's images (the
        /// og:image is often a lifestyle banner); `og:image` otherwise.
        gallery: Option<&'static str>,
    },
}

/// Brand (lower case, letters and digits only) → its official catalog.
const CATALOGS: &[(&str, Catalog)] = &[
    ("hyperx", Catalog::Shopify("hyperx.com")),
    ("audeze", Catalog::Shopify("www.audeze.com")),
    ("keychron", Catalog::Shopify("www.keychron.com")),
    ("pulsar", Catalog::Shopify("www.pulsar.gg")),
    ("lamzu", Catalog::Shopify("lamzu.com")),
    ("vxe", Catalog::Shopify("vxe.com")),
    ("glorious", Catalog::Shopify("www.gloriousgaming.com")),
    ("attackshark", Catalog::Shopify("attackshark.com")),
    ("endgamegear", Catalog::Shopify("endgamegear.com")),
    ("ajazz", Catalog::Shopify("ajazzbrand.com")),
    (
        "steelseries",
        Catalog::Sitemap {
            url: "https://steelseries.com/sitemap-products.xml",
            page_path: "/",
            image_hosts: &["ctfassets.net", "steelseries.com"],
            gallery: Some("buy"),
        },
    ),
    (
        "corsair",
        Catalog::Sitemap {
            url: "https://www.corsair.com/us-sitemap-products-1.xml",
            page_path: "/p/",
            image_hosts: &["corsair.com"],
            gallery: None,
        },
    ),
    (
        "turtlebeach",
        Catalog::Sitemap {
            url: "https://www.turtlebeach.com/sitemap.xml",
            page_path: "/products/",
            image_hosts: &["shopify.com", "turtlebeach.com"],
            gallery: None,
        },
    ),
];

pub(crate) fn brand_key(brand: &str) -> String {
    brand.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_ascii_lowercase()
}

/// The words that tell this model apart: the brand's own name says nothing.
pub(crate) fn distinguishing_tokens(brand: &str, model: &str) -> Vec<String> {
    let brand_words = model_tokens(brand);
    let joined = brand_key(brand);
    model_tokens(model)
        .into_iter()
        .filter(|token| !brand_words.contains(token) && *token != joined)
        .filter(|token| !matches!(token.as_str(), "gaming" | "pro" | "usb" | "receiver" | "dongle" | "edition"))
        .collect()
}

fn words(text: &str) -> Vec<String> {
    text.to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}

/// Lower is better; `None` when some model word is missing. Every word
/// past the model's own counts against a candidate, accessories most.
pub(crate) fn match_cost(candidate: &str, tokens: &[String]) -> Option<usize> {
    if tokens.is_empty() {
        return None;
    }
    let found = words(candidate);
    if !tokens.iter().all(|token| found.contains(token)) {
        return None;
    }
    const ACCESSORY: &[&str] = &[
        "bundle", "skates", "feet", "grip", "grips", "tape", "cable", "case", "dongle", "receiver", "replacement",
        "earpads", "cushions", "kit", "keycaps", "pad", "mousepad", "dock", "adapter", "stand", "refurbished",
        "accessories", "accessory", "parts", "spare", "mic", "boom", "microphone", "charger",
    ];
    let accessories = found.iter().filter(|w| ACCESSORY.contains(&w.as_str())).count();
    Some(found.len().saturating_sub(tokens.len()) + accessories * 20)
}

/// A smaller rendition where the image host offers one: full-size product
/// shots run to several megabytes.
fn sized(url: &str) -> String {
    if url.contains("cdn.shopify.com/") || url.contains("/cdn/shop/") {
        let joiner = if url.contains('?') { '&' } else { '?' };
        return format!("{url}{joiner}width=800");
    }
    if url.contains("images.ctfassets.net/") {
        let base = url.split('?').next().unwrap_or(url);
        return format!("{base}?w=800&fm=png");
    }
    if let Some((head, tail)) = url.split_once("assets.corsair.com/image/upload/") {
        // Cloudinary: a leading transformation (often a 96 px thumbnail in
        // og:image) is replaced, not chained.
        let (first, rest) = tail.split_once('/').unwrap_or((tail, ""));
        let is_transform = first.contains('_') && !first.starts_with('v');
        let tail = if is_transform { rest.to_string() } else { tail.to_string() };
        return format!("{head}assets.corsair.com/image/upload/w_800/{tail}");
    }
    url.to_string()
}

fn shopify_image(client: &Web, host: &str, model: &str, tokens: &[String]) -> Option<String> {
    let url = reqwest::Url::parse_with_params(
        &format!("https://{host}/search/suggest.json"),
        &[("q", model), ("resources[type]", "product"), ("resources[limit]", "10")],
    )
    .ok()?;
    let body = client.json(client.get(url))?;
    let products = body.pointer("/resources/results/products")?.as_array()?;
    let (_, image) = products
        .iter()
        .filter_map(|product| {
            let cost = match_cost(product.get("title")?.as_str()?, tokens)?;
            let image = product
                .get("image")
                .and_then(|v| v.as_str())
                .or_else(|| product.pointer("/featured_image/url").and_then(|v| v.as_str()))?;
            let image = if image.starts_with("//") { format!("https:{image}") } else { image.to_string() };
            host_allowed(&image, &["shopify.com", host.trim_start_matches("www.")]).then_some((cost, image))
        })
        .min_by_key(|(cost, _)| *cost)?;
    download_image(client, &sized(&image))
}

/// The product pages a sitemap lists, without their query strings.
fn sitemap_pages(xml: &str, page_path: &str) -> Vec<String> {
    let mut pages: Vec<String> = xml
        .split("<loc>")
        .skip(1)
        .filter_map(|part| part.split("</loc>").next())
        .map(|url| url.trim().replace("&amp;", "&"))
        .map(|url| url.split('?').next().unwrap_or_default().to_string())
        .filter(|url| reqwest::Url::parse(url).is_ok_and(|u| u.path().contains(page_path)))
        .collect();
    pages.sort();
    pages.dedup();
    pages
}

fn og_image(html: &str) -> Option<String> {
    for marker in ["property=\"og:image\" content=\"", "property=\"og:image:secure_url\" content=\"", "property=\"og:image:url\" content=\""] {
        if let Some(found) = between(html, marker, '"') {
            let found = found.replace("&amp;", "&");
            let https = match found.strip_prefix("http://") {
                Some(rest) => format!("https://{rest}"),
                None if found.starts_with("//") => format!("https:{found}"),
                None => found,
            };
            return Some(https);
        }
    }
    None
}

/// The page's own product shot for this model: an image whose file name is
/// marked with `marker` and names the model, black and first preferred.
fn gallery_image(html: &str, marker: &str, image_hosts: &[&str], tokens: &[String]) -> Option<String> {
    html.split("https://")
        .skip(1)
        .filter_map(|part| {
            let end = part.find(['"', '\\', '?', ' ', '\'', ')', '<']).unwrap_or(part.len());
            let url = format!("https://{}", &part[..end]);
            let file = url.rsplit('/').next()?.to_ascii_lowercase();
            let file = file.split("__").next()?.to_string();
            let image = file.ends_with(".png") || file.ends_with(".jpg") || file.ends_with(".webp");
            if !image || !file.contains(marker) || !host_allowed(&url, image_hosts) {
                return None;
            }
            match_cost(&file, tokens)?;
            // Words a product shot's name always carries do not count; an
            // edition's name ("wow", "diablo") does.
            const NEUTRAL: &[&str] = &["pdp", "img", "imgbuy", "buy", "buyimg", "png", "jpg", "webp", "black", "white", "primary", "on"];
            let extra = words(&file)
                .iter()
                .filter(|w| !tokens.contains(w) && !NEUTRAL.contains(&w.as_str()) && !w.chars().all(|c| c.is_ascii_digit()))
                .count();
            Some(((extra, !file.contains("black"), file), url))
        })
        .min_by(|(a, _), (b, _)| a.cmp(b))
        .map(|(_, url)| url)
}

fn sitemap_image(
    client: &Web,
    sitemap: &str,
    page_path: &str,
    image_hosts: &[&str],
    gallery: Option<&str>,
    tokens: &[String],
) -> Option<String> {
    let xml = get_text(client, sitemap, None)?;
    let page = sitemap_pages(&xml, page_path)
        .into_iter()
        .filter_map(|page| {
            let path = reqwest::Url::parse(&page).ok()?.path().to_string();
            Some((match_cost(&path, tokens)?, page))
        })
        .min_by_key(|(cost, page)| (*cost, page.len()))?
        .1;
    let html = get_text(client, &page, None)?;
    let image = gallery
        .and_then(|marker| gallery_image(&html, marker, image_hosts, tokens))
        .or_else(|| og_image(&html))?;
    if image.contains("logo") || !host_allowed(&image, image_hosts) {
        return None;
    }
    download_image(client, &sized(&image))
}

fn catalog_image(client: &Web, brand: &str, model: &str) -> Option<String> {
    let key = brand_key(brand);
    let (_, catalog) = CATALOGS.iter().find(|(name, _)| *name == key)?;
    let tokens = distinguishing_tokens(brand, model);
    if tokens.is_empty() {
        return None;
    }
    match catalog {
        Catalog::Shopify(host) => shopify_image(client, host, model, &tokens),
        Catalog::Sitemap { url, page_path, image_hosts, gallery } => {
            sitemap_image(client, url, page_path, image_hosts, *gallery, &tokens)
        }
    }
}

fn between<'a>(text: &'a str, start: &str, end: char) -> Option<&'a str> {
    let rest = text.get(text.find(start)? + start.len()..)?;
    let stop = rest.find(end)?;
    Some(&rest[..stop])
}

pub fn lookup(brand: &str, model: &str) -> Lookup {
    if searchable_query(brand, model).is_none() {
        return Ok(None);
    }
    let client = Web::new()?;
    client.outcome(match brand.trim().to_ascii_lowercase().as_str() {
        "razer" => razer_image(&client, model),
        "logitech" | "logitech g" => logitech_image(&client, model),
        "soundcore" | "anker" => soundcore_image(&client, model),
        _ => catalog_image(&client, brand, model),
    })
}

fn logo_query(brand: &str) -> Option<String> {
    let brand = brand.trim();
    (brand.chars().count() >= 2 && !crate::public_id::holds_address(brand)).then(|| format!("{brand} logo"))
}

/// A mark for a brand that is not in the bundled logo set.
pub fn lookup_logo(brand: &str) -> Lookup {
    let Some(query) = logo_query(brand) else {
        return Ok(None);
    };
    let client = Web::new()?;
    let mut urls = commons_candidates(&client, &query);
    urls.extend(wikipedia_candidates(&client, &query));
    client.outcome(first_image(&client, urls))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_with_an_address_is_not_looked_up() {
        assert_eq!(searchable_query("Device", "Bluetooth 00:11:22:33:44:55"), None);
        assert_eq!(searchable_query("Device", "Pad001122334455"), None);
        assert!(searchable_query("Logitech", "PRO X2").is_some());
        // An unknown maker's brand is spelled from what Windows calls it.
        let brand = crate::devices::Brand::classify("Pad001122334455", "").label();
        assert!(crate::public_id::tests::squeezed(&brand).contains("001122334455"), "{brand}");
        assert_eq!(logo_query(&brand), None);
        assert_eq!(searchable_query(&brand, "Travel Pad"), None);
        assert_eq!(logo_query(" Ajazz ").as_deref(), Some("Ajazz logo"));
    }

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
    fn the_image_client_does_not_follow_to_another_site() {
        let url = |text: &str| reqwest::Url::parse(text).unwrap();
        let chain = |hops: usize, first: &str| -> Vec<reqwest::Url> { (0..hops).map(|_| url(first)).collect() };
        let ok = |first: &str, next: &str| redirect_ok(&chain(1, first), &url(next));

        assert!(ok("https://www.logitechg.com/a", "https://resource.logitechg.com/b.png"));
        assert!(ok("https://logitechg.com/a", "https://www.logitechg.com/b"));
        assert!(ok("https://en.wikipedia.org/a", "https://en.wikipedia.org/b"));
        assert!(ok("https://logitechg.com/a", "https://www.logitech.com/b"), "a listed pair");
        assert!(ok("https://www.razer.com/a", "https://assets3.razerzone.com/b.png"), "a listed pair");

        assert!(!ok("https://www.logitechg.com/a", "https://upload.wikimedia.org/b.png"), "another site");
        assert!(!ok("https://www.logitechg.com/a", "http://www.logitechg.com/b"), "http");
        assert!(!ok("https://www.logitechg.com/a", "https://logitechg.com.example.net/b"), "look-alike");
        assert!(!ok("https://www.logitechg.com/a", "https://notlogitechg.com/b"), "suffix without a dot");
        assert!(!ok("https://www.logitechg.com/a", "https://www.logitechg.com:8443/b"), "another port");
        for next in ["https://127.0.0.1/b", "https://[::1]/b", "https://10.0.0.5/b", "https://localhost/b", "https://192.168.1.1/b"] {
            assert!(!ok("https://www.logitechg.com/a", next), "{next}");
        }
        // The first URL, not the previous hop, is the site.
        let walked = [url("https://www.logitechg.com/a"), url("https://logitech.com/b")];
        assert!(!redirect_ok(&walked, &url("https://logitech.com.evil.test/c")));
        assert!(redirect_ok(&chain(5, "https://www.logitechg.com/a"), &url("https://www.logitechg.com/b")));
        assert!(!redirect_ok(&chain(6, "https://www.logitechg.com/a"), &url("https://www.logitechg.com/b")), "a sixth hop");
        // A first URL with nothing to compare against follows nothing.
        for first in ["https://127.0.0.1/a", "https://com/a", "https://nas/a", "https://www.com/a"] {
            assert!(!ok(first, first), "{first}");
        }
    }

    #[test]
    fn host_allowed_reads_the_parsed_host() {
        let razer = &["razerzone.com"];
        assert!(host_allowed("https://ASSETS3.RazerZone.com/a.png", razer), "case");
        assert!(host_allowed("https://assets3.razerzone.com:8443/a.png", razer), "the port is not the host");
        assert!(!host_allowed("https://assets3.razerzone.com./a.png", razer), "a trailing dot is not matched");
        assert!(!host_allowed("https://razerzone.com.example.net/a.png", razer));
        assert!(!host_allowed("https://1.2.3.4/a.png", razer));
        assert!(host_allowed("https://1.2.3.4/a.png", &["1.2.3.4"]), "an address matches only itself");
        assert!(host_allowed("https://shop.com/a.png", &["com"]), "a bare public suffix opens a whole domain: never pass one");
    }

    const LONG: std::time::Duration = std::time::Duration::from_secs(60);

    /// One byte per read, each after a pause: a server that never quite stalls.
    struct Trickle;
    impl std::io::Read for Trickle {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            std::thread::sleep(std::time::Duration::from_millis(20));
            buf[0] = 1;
            Ok(1)
        }
    }

    /// Fails once with `Interrupted`, then reads from `data`.
    struct Interrupted<'a>(bool, &'a [u8]);
    impl std::io::Read for Interrupted<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if !std::mem::replace(&mut self.0, true) {
                return Err(std::io::ErrorKind::Interrupted.into());
            }
            std::io::Read::read(&mut self.1, buf)
        }
    }

    #[test]
    fn a_read_has_a_total_time_limit_and_survives_an_interrupt() {
        let started = std::time::Instant::now();
        let err = read_capped(Trickle, None, MAX_BYTES, std::time::Duration::from_millis(200)).unwrap_err();
        assert_eq!(err, "took too long");
        assert!(started.elapsed() < std::time::Duration::from_secs(3));
        assert_eq!(read_capped(Interrupted(false, b"abc"), None, 10, LONG).unwrap(), b"abc");
    }

    #[test]
    fn a_hop_stays_under_the_roots_the_code_really_uses() {
        let url = |text: &str| reqwest::Url::parse(text).unwrap();
        let ok = |first: &str, next: &str| redirect_ok(&[url(first)], &url(next));
        assert!(ok("https://resource.logitechg.com/a.png", "https://resource.logitech.com/a.png"));
        assert!(ok("https://resource.logitechg.com/a.png", "https://www.logitechg.com/a.png"));
        assert!(ok("https://assets3.razerzone.com/a.png", "https://assets2.razerzone.com/a.png"));
        assert!(ok("https://assets3.razerzone.com/a.png", "https://www.razer.com/a.png"));
        assert!(!ok("https://resource.logitechg.com/a.png", "https://assets3.razerzone.com/a.png"));
        assert!(!ok("https://resource.logitechg.com/a.png", "https://logitechg.com.example.net/a.png"));
        // A shared image host is no root: it does not open other people's sub-domains.
        for first in ["https://cdn.shopify.com/a.png", "https://res.cloudinary.com/a.png", "https://images.ctfassets.net/a.png"] {
            let other = first.replacen("://", "://other.", 1).replace("other.cdn.", "other.").replace("other.res.", "other.").replace("other.images.", "other.");
            assert!(!ok(first, &other), "{first} -> {other}");
        }
        assert!(!ok("https://cdn.shopify.com/a.png", "https://shopify.com/a.png"));
    }

    #[test]
    fn the_image_client_does_not_follow_a_redirect_it_refuses() {
        use std::io::{Read, Write};
        let target = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        target.set_nonblocking(true).unwrap();
        let first = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let first_url = format!("http://{}/", first.local_addr().unwrap());
        let location = format!("http://{}/", target.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = first.accept().unwrap();
            let mut request = [0_u8; 1024];
            let _ = stream.read(&mut request);
            let _ = stream.write_all(format!("HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes());
        });
        let client = client_builder().no_proxy().build().unwrap();
        let response = client.get(&first_url).send().unwrap();
        server.join().unwrap();
        assert_eq!(response.status().as_u16(), 302, "the answer is the redirect itself");
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(target.accept().is_err(), "nothing connected to the second listener");
    }

    #[test]
    fn a_site_that_gives_no_answer_is_not_a_site_without_a_picture() {
        use std::io::{Read, Write};
        // One answer per address; nothing listens once it is given.
        let answers = |status: &'static str| {
            let site = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/", site.local_addr().unwrap());
            std::thread::spawn(move || {
                let (mut stream, _) = site.accept().unwrap();
                let _ = stream.read(&mut [0; 1024]);
                let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            });
            url
        };
        let ask = |url: &str| {
            let web = Web { client: client_builder().no_proxy().build().unwrap(), unreached: Cell::new(false) };
            web.outcome(download_image(&web, url))
        };
        assert!(matches!(ask(&answers("404 Not Found")), Ok(None)));
        assert!(ask(&answers("503 Service Unavailable")).is_err());
        assert!(ask(&answers("429 Too Many Requests")).is_err());
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        assert!(ask(&format!("http://{closed}/")).is_err());
    }

    #[test]
    fn an_answer_that_breaks_off_is_not_a_missing_picture() {
        use std::io::{Read, Write};
        let site = |length: usize| {
            let site = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/", site.local_addr().unwrap());
            std::thread::spawn(move || {
                let (mut stream, _) = site.accept().unwrap();
                let _ = stream.read(&mut [0; 1024]);
                let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {length}\r\nConnection: close\r\n\r\nabc");
            });
            url
        };
        let web = || Web { client: client_builder().no_proxy().build().unwrap(), unreached: Cell::new(false) };
        let image = web();
        assert!(image.outcome(download_image(&image, &site(1000))).is_err());
        let json = web();
        assert!(json.json(json.get(site(1000))).is_none() && json.unreached.get());
        let page = web();
        assert!(get_text(&page, &site(1000), None).is_none() && page.unreached.get());
        // Whole but no picture, or too large: the site did answer.
        let other = web();
        assert!(matches!(other.outcome(download_image(&other, &site(3))), Ok(None)));
        assert!(matches!(other.outcome(download_image(&other, &site(MAX_BYTES + 1))), Ok(None)));
    }

    #[test]
    fn a_picture_address_on_http_is_read_as_https() {
        let page = |url: &str| format!(r#"<meta property="og:image" content="{url}"/>"#);
        assert_eq!(og_image(&page("http://a.ctfassets.net/x.png")).as_deref(), Some("https://a.ctfassets.net/x.png"));
        assert_eq!(og_image(&page("//a.ctfassets.net/x.png")).as_deref(), Some("https://a.ctfassets.net/x.png"));
        assert_eq!(og_image(&page("https://a.ctfassets.net/x.png")).as_deref(), Some("https://a.ctfassets.net/x.png"));
    }

    #[test]
    fn a_read_stops_at_the_cap_whatever_the_server_says() {
        let body = vec![7_u8; 20_000];
        assert_eq!(read_capped(&body[..], None, 20_000, LONG).unwrap().len(), 20_000);
        assert!(read_capped(&body[..], None, 19_999, LONG).is_err(), "no Content-Length");
        assert!(read_capped(&body[..], Some(10), 19_999, LONG).is_err(), "a Content-Length that understates");
        assert!(read_capped(&b""[..], Some(20_001), 20_000, LONG).is_err(), "refused before reading");
        assert!(read_capped(&body[..], Some(20_000), 20_000, LONG).is_ok());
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

    #[test]
    fn catalog_matching_wants_whole_model_words() {
        let tokens = distinguishing_tokens("SteelSeries", "SteelSeries Arctis Nova 7");
        assert_eq!(tokens, ["arctis", "nova", "7"]);
        let plain = match_cost("/gaming-headsets/arctis-nova-7", &tokens).unwrap();
        let gen2 = match_cost("/gaming-headsets/arctis-nova-7-gen-2", &tokens).unwrap();
        assert!(plain < gen2);
        assert_eq!(match_cost("/gaming-headsets/arctis-nova-7p", &tokens), None, "7p is another model");

        let shark = distinguishing_tokens("Attack Shark", "Attack Shark X11");
        assert_eq!(shark, ["x11"]);
        assert_eq!(match_cost("ATTACK SHARK X11SE Wireless Gaming Mouse", &shark), None);
        let mouse = match_cost("ATTACK SHARK X11 Wireless Gaming Mouse", &shark).unwrap();
        let skates = match_cost("ATTACK SHARK X11 Mouse Skates", &shark).unwrap();
        assert!(mouse < skates, "accessories lose to the product");

        assert!(distinguishing_tokens("Corsair", "Corsair Wireless Headset").is_empty(), "nothing to search for");
        assert!(match_cost("anything", &[]).is_none());
    }

    #[test]
    fn sitemaps_and_renditions() {
        let xml = "<urlset><url><loc>https://steelseries.com/gaming-headsets/arctis-nova-7?color=black&amp;x=1</loc></url>\
                   <url><loc>https://steelseries.com/gaming-headsets/arctis-nova-7?color=white</loc></url>\
                   <url><loc>https://www.corsair.com/us/en/c/headsets</loc></url></urlset>";
        assert_eq!(sitemap_pages(xml, "/"), [
            "https://steelseries.com/gaming-headsets/arctis-nova-7",
            "https://www.corsair.com/us/en/c/headsets"
        ]);
        assert!(sitemap_pages(xml, "/p/").is_empty());
        assert_eq!(
            og_image(r#"<meta property="og:image" content="https://a.ctfassets.net/x.png?w=1&amp;h=2"/>"#).as_deref(),
            Some("https://a.ctfassets.net/x.png?w=1&h=2")
        );
        assert_eq!(sized("https://cdn.shopify.com/s/files/a.png?v=1"), "https://cdn.shopify.com/s/files/a.png?v=1&width=800");
        assert_eq!(sized("https://images.ctfassets.net/a/b.png?w=1200&fm=jpg"), "https://images.ctfassets.net/a/b.png?w=800&fm=png");
        assert_eq!(
            sized("https://assets.corsair.com/image/upload/v1/products/a.png"),
            "https://assets.corsair.com/image/upload/w_800/v1/products/a.png"
        );
        assert_eq!(
            sized("https://assets.corsair.com/image/upload/c_scale%2Cq_auto%2Cw_96/products/a.png"),
            "https://assets.corsair.com/image/upload/w_800/products/a.png"
        );
        assert_eq!(brand_key("Endgame Gear"), "endgamegear");

        let page = r#"<img src="https://images.ctfassets.net/a/1/arctis_nova_7p_black_pdp_img_buy_01.png__1920x1080.png?w=1">
            <img src="https://images.ctfassets.net/a/2/arctis_nova_7_white_pdp_img_buy_01.png__1920x1080.png">
            <img src="https://images.ctfassets.net/a/3/arctis_nova_7_black_pdp_img_buy_02.png__1920x1080.png">
            <img src="https://images.ctfassets.net/a/5/arctis_nova_7_wow_img_buy_01.png__1920x1080.png">
            <img src="https://images.ctfassets.net/a/4/arctis_nova_7_lifestyle.png">"#;
        let tokens = distinguishing_tokens("SteelSeries", "Arctis Nova 7");
        assert_eq!(
            gallery_image(page, "buy", &["ctfassets.net"], &tokens).as_deref(),
            Some("https://images.ctfassets.net/a/3/arctis_nova_7_black_pdp_img_buy_02.png__1920x1080.png")
        );
    }

    /// Fetches real pictures from the brands' sites.
    #[test]
    #[ignore]
    fn catalogs_live() {
        for (brand, model) in [
            ("Ajazz", "Ajazz AJ159 Apex"),
            ("HyperX", "HyperX Cloud Alpha Wireless"),
            ("Audeze", "Audeze Maxwell"),
            ("SteelSeries", "SteelSeries Arctis Nova 7"),
            ("Corsair", "Corsair Virtuoso"),
            ("Glorious", "Model O 2 Wireless"),
            ("Pulsar", "X2 CrazyLight"),
            ("Turtle Beach", "Stealth Pro"),
            ("Corsair", "Corsair Wireless Headset"),
        ] {
            let found = lookup(brand, model).ok().flatten();
            println!("{brand:12} {model:32} {}", found.as_deref().map_or("-".into(), |u| format!("{} bytes", u.len())));
        }
    }
}
