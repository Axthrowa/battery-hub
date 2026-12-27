// Copyright (c) 2026 AxthrowA. All rights reserved.
//! The mini HUD: a small always-on-top window with every device's level, to
//! glance at while playing (borderless window games) or working. It can be
//! dragged anywhere and remembers where; its opacity and colour are settings.
//!
//! It is a plain Win32 window drawn with Direct2D (`hud_window`), not a
//! webview: it is the one window that stays open all day, and without it the
//! WebView2 processes can close whenever the dashboard and tray card are.
//! What it shows is decided here, from the tray process's own snapshot and
//! the dashboard's stores, so it needs nothing from the frontend.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::Value;
use tauri::{AppHandle, PhysicalPosition};
use tauri_plugin_store::StoreExt;

use crate::devices::{DeviceKind, DeviceReading};
use crate::hud_art::{self, Art, Tone};
use crate::LockExt;

const POSITION_KEY: &str = "hudPosition";
/// Roughly the HUD's width, for its first spot at the top right.
const WIDTH: f64 = 140.0;
const MARGIN: f64 = 24.0;

/// Opacity in percent, 30–100.
static OPACITY: AtomicU8 = AtomicU8::new(85);
/// The HUD's background, 0xRRGGBB.
pub(crate) const DEFAULT_COLOR: u32 = 0x08_0d_14;
static COLOR: AtomicU32 = AtomicU32::new(DEFAULT_COLOR);
/// Where the HUD was last dragged, not yet written down. A drag fires dozens
/// of moves a second; the spot is saved once, when the HUD or the app closes.
static MOVED_TO: Mutex<Option<PhysicalPosition<i32>>> = Mutex::new(None);
static APP: OnceLock<AppHandle> = OnceLock::new();

#[derive(Debug, Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HudConfig {
    pub(crate) enabled: bool,
    pub(crate) opacity: u8,
    /// Background colour, 0xRRGGBB.
    #[serde(default = "default_color")]
    pub(crate) color: u32,
}

fn default_color() -> u32 {
    DEFAULT_COLOR
}

pub(crate) fn clamp_opacity(opacity: u8) -> u8 {
    opacity.clamp(30, 100)
}

/// All the chosen devices, only the one with the least battery left, or one at a time in turn.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Mode {
    #[default]
    All,
    Lowest,
    Cycle,
}

/// What the HUD takes from the dashboard's settings.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct HudSettings {
    pub(crate) mode: Mode,
    /// Devices left out of the HUD (Settings → Appearance).
    pub(crate) left_out: Vec<String>,
    /// The dashboard's order: pinned cards first, hidden cards nowhere.
    pub(crate) pinned: Vec<String>,
    /// The order the user dragged the cards into.
    pub(crate) order: Vec<String>,
    pub(crate) hidden: Vec<String>,
}

impl HudSettings {
    pub(crate) fn from_value(settings: &Value) -> Self {
        let strings = |key: &str| -> Vec<String> {
            settings
                .get(key)
                .and_then(Value::as_array)
                .map(|list| list.iter().filter_map(Value::as_str).map(str::to_owned).collect())
                .unwrap_or_default()
        };
        Self {
            mode: match settings.get("hudMode").and_then(Value::as_str) {
                Some("lowest") => Mode::Lowest,
                Some("cycle") => Mode::Cycle,
                _ => Mode::All,
            },
            left_out: strings("hudHidden"),
            pinned: strings("pinnedDevices"),
            order: strings("deviceOrder"),
            hidden: settings
                .get("hiddenDevices")
                .and_then(Value::as_object)
                .map(|map| map.keys().cloned().collect())
                .unwrap_or_default(),
        }
    }
}

fn is_generic_model(model: &str) -> bool {
    let value = model.trim().to_lowercase();
    value.chars().count() < 2
        || matches!(
            value.as_str(),
            "device"
                | "bluetooth device"
                | "wireless device"
                | "wireless mouse"
                | "wireless keyboard"
                | "bluetooth mouse"
                | "bluetooth keyboard"
                | "hid battery device"
                | "usb gaming mouse"
        )
        || value.contains("receiver")
        || value.contains("dongle")
}

/// Brand and model, as the dashboard names a card (`src/lib/identity.ts`).
pub(crate) fn identity(device: &DeviceReading) -> String {
    let model = if device.model.is_empty() { &device.product } else { &device.model };
    let model = model.trim();
    if !is_generic_model(model) {
        return format!("{} {model}", device.brand_label);
    }
    if !device.device_id.is_empty() {
        return device.device_id.clone();
    }
    if !model.is_empty() {
        return model.to_owned();
    }
    device.product.trim().to_owned()
}

/// The card-picture key for a name (`src/lib/imageMap.ts`).
pub(crate) fn image_key(name: &str) -> String {
    name.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}

/// The devices the HUD draws, in the dashboard's order. `Cycle` keeps them
/// all; the window takes one at a time.
pub(crate) fn chosen<'a>(devices: &'a [DeviceReading], settings: &HudSettings) -> Vec<&'a DeviceReading> {
    let (mut top, mut rest) = (Vec::new(), Vec::new());
    for device in devices.iter().filter(|device| device.ok) {
        let id = identity(device);
        if settings.hidden.contains(&id) || settings.left_out.contains(&id) {
            continue;
        }
        if settings.pinned.contains(&id) {
            top.push(device);
        } else {
            rest.push(device);
        }
    }
    // Devices without a place come last, as they were (`src/lib/deviceOrder.ts`).
    let place = |device: &&DeviceReading| {
        let id = identity(device);
        settings.order.iter().position(|known| *known == id).unwrap_or(usize::MAX)
    };
    top.sort_by_key(place);
    rest.sort_by_key(place);
    top.append(&mut rest);
    if settings.mode != Mode::Lowest {
        return top;
    }
    let lowest = top
        .iter()
        .filter(|device| device.percent.is_some())
        .min_by_key(|device| device.percent)
        .or(top.first())
        .copied();
    lowest.into_iter().collect()
}

/// "84%", "~84%" inside an estimated step, "—" without a level.
pub(crate) fn level_text(device: &DeviceReading) -> String {
    match device.percent {
        None => "—".to_owned(),
        Some(percent) => {
            let estimated = device.percent_range.is_some_and(|[low, high]| low != high) && !device.full;
            format!("{}{percent}%", if estimated { "~" } else { "" })
        }
    }
}

/// Whether the device settings window has anything for it (`src/lib/capabilities.ts`).
pub(crate) fn has_settings(device: &DeviceReading) -> bool {
    device.mouse_config.is_some()
        || device.firmware.is_some()
        || device.vendor_app
        || (device.kind == DeviceKind::Headset && device.history_key.is_some())
}

/// One line of the HUD, ready to draw.
#[derive(Debug, Clone)]
pub(crate) struct Row {
    /// The card identity: what a click on the picture opens.
    pub(crate) id: String,
    pub(crate) art: Option<Arc<Art>>,
    pub(crate) level: Option<u8>,
    pub(crate) text: String,
    pub(crate) tone: Tone,
    /// The fill climbs and the bolt in the battery blinks while charging.
    pub(crate) charging: bool,
    pub(crate) clickable: bool,
}

/// Everything the window draws.
#[derive(Debug, Clone, Default)]
pub(crate) struct View {
    pub(crate) rows: Vec<Row>,
    pub(crate) cycle: bool,
}

pub(crate) fn view() -> View {
    VIEW.locked().clone()
}

pub(crate) fn look() -> (u8, u32) {
    (OPACITY.load(Ordering::Relaxed), COLOR.load(Ordering::Relaxed))
}

static VIEW: Mutex<View> = Mutex::new(View { rows: Vec::new(), cycle: false });
static SETTINGS: Mutex<Option<HudSettings>> = Mutex::new(None);
static DEVICES: Mutex<Vec<DeviceReading>> = Mutex::new(Vec::new());
/// Card pictures by `image_key`, as stored (`data:` URIs). Each is turned
/// into a picture only when a shown device needs it (`source_art`).
type Cards = HashMap<String, String>;
static CARDS: Mutex<Option<Cards>> = Mutex::new(None);
/// Catalogue pictures and Windows thumbnails by source; `None` for one that would not load.
static SOURCES: Mutex<Option<HashMap<String, Option<Arc<Art>>>>> = Mutex::new(None);
const MAX_SOURCES: usize = 64;

fn cutout(uri: &str) -> bool {
    uri.starts_with("data:image/png") || uri.starts_with("data:image/webp")
}

/// A catalogue picture (`/devices/…` inside the app) or a `data:` URI.
fn source_art(app: &AppHandle, source: &str) -> Option<Arc<Art>> {
    // A data URI is keyed by a hash rather than kept whole.
    let key = if source.starts_with("data:") {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        source.hash(&mut hasher);
        format!("{}:{:x}", source.len(), hasher.finish())
    } else {
        source.to_owned()
    };
    let mut cache = SOURCES.locked();
    let cache = cache.get_or_insert_with(HashMap::new);
    if let Some(found) = cache.get(&key) {
        return found.clone();
    }
    let bytes = if source.starts_with("data:") {
        hud_art::data_uri_bytes(source)
    } else if let Some(path) = source.strip_prefix('/') {
        app.asset_resolver().get(path.to_owned()).map(|asset| asset.bytes)
    } else {
        None
    };
    let art = bytes.and_then(|bytes| hud_art::picture(&bytes)).map(Arc::new);
    if cache.len() >= MAX_SOURCES {
        cache.clear();
    }
    cache.insert(key, art.clone());
    art
}

/// The picture stored for a card, under the key used up to 0.7.0 (a-z and
/// digits only) as long as there is no newer one.
fn card_picture<'a>(cards: &'a Cards, name: &str) -> Option<&'a str> {
    let old = || name.to_lowercase().chars().filter(char::is_ascii_alphanumeric).collect::<String>();
    cards.get(&image_key(name)).or_else(|| cards.get(&old())).map(String::as_str)
}

/// The picture the web HUD showed: the device's own cutout, the catalogue
/// cutout, any card photo, then Windows' thumbnail for an unknown kind.
fn art_for(app: &AppHandle, device: &DeviceReading, cards: &Cards) -> Option<Arc<Art>> {
    let card = card_picture(cards, &identity(device));
    if let Some(art) = card.filter(|uri| cutout(uri)).and_then(|uri| source_art(app, uri)) {
        return Some(art);
    }
    if let Some(art) = device.catalog_image.as_deref().and_then(|source| source_art(app, source)) {
        return Some(art);
    }
    if let Some(art) = card.and_then(|uri| source_art(app, uri)) {
        return Some(art);
    }
    if device.kind == DeviceKind::Device {
        return device.image.as_deref().and_then(|source| source_art(app, source));
    }
    None
}

fn read_settings(app: &AppHandle) -> HudSettings {
    app.store("settings.json")
        .ok()
        .and_then(|store| store.get("settings"))
        .map(|value| HudSettings::from_value(&value))
        .unwrap_or_default()
}

fn read_cards(app: &AppHandle) -> Cards {
    let Some(Value::Object(map)) = app.store("card-images.json").ok().and_then(|store| store.get("cardImages")) else {
        return HashMap::new();
    };
    map.into_iter().filter_map(|(key, uri)| Some((key, uri.as_str()?.to_owned()))).collect()
}

/// Work out the rows again and have the window draw them.
fn rebuild(app: &AppHandle) {
    let settings = SETTINGS.locked().get_or_insert_with(|| read_settings(app)).clone();
    let mut cards = CARDS.locked();
    let cards = cards.get_or_insert_with(|| read_cards(app));
    let devices = DEVICES.locked().clone();
    let rows = chosen(&devices, &settings)
        .into_iter()
        .map(|device| Row {
            id: identity(device),
            art: art_for(app, device, cards),
            level: device.percent,
            text: level_text(device),
            tone: Tone::of(device.percent),
            charging: device.charging && !device.full,
            clickable: has_settings(device),
        })
        .collect();
    *VIEW.locked() = View { rows, cycle: settings.mode == Mode::Cycle };
    crate::hud_window::redraw();
}

/// A new snapshot: the tray process calls this with what the tray shows.
pub(crate) fn show_devices(app: &AppHandle, devices: &[DeviceReading]) {
    *DEVICES.locked() = devices.to_vec();
    if crate::hud_window::is_open() {
        rebuild(app);
    }
}

/// The dashboard saved one of its stores.
pub(crate) fn store_changed(app: &AppHandle, file: &str) {
    match file {
        "settings.json" => *SETTINGS.locked() = None,
        "card-images.json" => *CARDS.locked() = None,
        _ => return,
    }
    if crate::hud_window::is_open() {
        rebuild(app);
    }
}

/// A click on a device's picture: the dashboard with that device's settings.
pub(crate) fn open_settings(id: String) {
    if let Some(app) = APP.get() {
        tauri::async_runtime::spawn(crate::commands::open_device_settings(app.clone(), id));
    }
}

/// A saved spot is used only while some screen still contains it.
fn saved_position(app: &AppHandle) -> Option<PhysicalPosition<i32>> {
    let value = crate::store::session_value(app, POSITION_KEY)?;
    let (x, y) = (value.get("x")?.as_i64()? as i32, value.get("y")?.as_i64()? as i32);
    let on_screen = app.available_monitors().ok()?.iter().any(|monitor| {
        let (at, size) = (monitor.position(), monitor.size());
        x >= at.x && y >= at.y && x < at.x + size.width as i32 && y < at.y + size.height as i32
    });
    on_screen.then_some(PhysicalPosition::new(x, y))
}

/// The top-right corner of the primary screen.
fn default_position(app: &AppHandle) -> Option<PhysicalPosition<i32>> {
    let monitor = app.primary_monitor().ok().flatten()?;
    let scale = monitor.scale_factor();
    let (at, size) = (monitor.position(), monitor.size());
    let x = at.x + size.width as i32 - ((WIDTH + MARGIN) * scale) as i32;
    Some(PhysicalPosition::new(x, at.y + (MARGIN * scale) as i32))
}

/// Open or close the HUD to match the setting.
pub(crate) fn apply(app: &AppHandle, config: HudConfig) {
    let _ = APP.set(app.clone());
    OPACITY.store(clamp_opacity(config.opacity), Ordering::Relaxed);
    COLOR.store(config.color & 0xff_ff_ff, Ordering::Relaxed);
    if config.enabled {
        if !crate::hud_window::is_open() {
            let place = saved_position(app).or_else(|| default_position(app)).unwrap_or(PhysicalPosition::new(0, 0));
            crate::hud_window::open(place);
        }
        rebuild(app);
    } else if crate::hud_window::is_open() {
        save_position(app);
        crate::hud_window::close();
        // Nothing to draw: the pictures can go until it opens again.
        *CARDS.locked() = None;
        *SOURCES.locked() = None;
    }
}

/// Remember where the HUD was dragged to; `save_position` writes it.
pub(crate) fn moved(position: PhysicalPosition<i32>) {
    *MOVED_TO.locked() = Some(position);
}

/// Write down a spot the HUD was dragged to since the last write.
pub(crate) fn save_position(app: &AppHandle) {
    let Some(position) = MOVED_TO.locked().take() else { return };
    crate::store::session_set(app, POSITION_KEY, serde_json::json!({ "x": position.x, "y": position.y }));
}

/// Settings → Appearance: the switch, the opacity and the colour.
#[tauri::command(async)]
pub(crate) fn set_hud(app: AppHandle, config: HudConfig) {
    apply(&app, config);
}

/// The tray card stays on screen for a while and only redraws a few rows:
/// WebView2's low memory target lets it drop caches a busy page would keep.
#[cfg(windows)]
pub(crate) fn ask_for_little_memory(window: &tauri::WebviewWindow) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{ICoreWebView2_19, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW};
    use windows_core_62::Interface;
    let _ = window.with_webview(|webview| {
        // SAFETY: COM calls on the controller wry created, made on its own
        // thread (with_webview runs there); a runtime without the interface
        // (before WebView2 1.0.1774) just keeps its default.
        unsafe {
            let Ok(core) = webview.controller().CoreWebView2() else { return };
            if let Ok(core) = core.cast::<ICoreWebView2_19>() {
                let _ = core.SetMemoryUsageTargetLevel(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW);
            }
        }
    });
}

#[cfg(not(windows))]
pub(crate) fn ask_for_little_memory(_window: &tauri::WebviewWindow) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::Brand;

    fn device(model: &str, percent: u8) -> DeviceReading {
        DeviceReading::ok(Brand::new("Logitech"), model, "2.4 GHz", percent, false)
    }

    #[test]
    fn opacity_stays_readable() {
        assert_eq!(clamp_opacity(0), 30);
        assert_eq!(clamp_opacity(85), 85);
        assert_eq!(clamp_opacity(255), 100);
    }

    #[test]
    fn the_hud_follows_the_dashboards_order_and_its_own_choices() {
        let devices = vec![device("PRO X2", 78), device("G915", 16), device("G PRO", 92)];
        let names = |list: Vec<&DeviceReading>| list.iter().map(|d| d.model.clone()).collect::<Vec<_>>();
        let mut settings = HudSettings::from_value(&serde_json::json!({
            "pinnedDevices": ["Logitech G PRO"],
            "hiddenDevices": { "Logitech G915": "" },
        }));
        assert_eq!(names(chosen(&devices, &settings)), ["G PRO", "PRO X2"]);
        settings.left_out = vec!["Logitech PRO X2".into()];
        assert_eq!(names(chosen(&devices, &settings)), ["G PRO"]);
        settings = HudSettings { mode: Mode::Lowest, ..HudSettings::default() };
        assert_eq!(names(chosen(&devices, &settings)), ["G915"]);
        settings = HudSettings::from_value(&serde_json::json!({
            "pinnedDevices": ["Logitech G915"],
            "deviceOrder": ["Logitech gone", "Logitech G PRO", "Logitech G915"],
        }));
        assert_eq!(names(chosen(&devices, &settings)), ["G915", "G PRO", "PRO X2"]);
        assert_eq!(HudSettings::from_value(&serde_json::json!({ "hudMode": "cycle" })).mode, Mode::Cycle);
    }

    /// The cases `src/lib/hudRules.test.ts` runs against the dashboard's own rules.
    #[test]
    fn the_dashboards_rules_give_the_same_answers() {
        let rules: Value = serde_json::from_str(include_str!("../../src/lib/hudRules.json")).unwrap();
        let text = |value: &Value, key: &str| value.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
        for case in rules["names"].as_array().unwrap() {
            let fields = &case["device"];
            let mut reading = device("", 50);
            reading.brand_label = text(fields, "brandLabel");
            reading.model = text(fields, "model");
            reading.product = text(fields, "product");
            reading.device_id = text(fields, "deviceId");
            assert_eq!(identity(&reading), text(case, "name"), "{fields}");
            assert_eq!(image_key(&text(case, "name")), text(case, "key"));
        }
        for case in rules["settings"].as_array().unwrap() {
            let fields = &case["device"];
            let mut reading = device("", 50);
            reading.kind = serde_json::from_value(fields["kind"].clone()).unwrap();
            reading.history_key = fields.get("historyKey").map(|_| text(fields, "historyKey"));
            reading.firmware = fields.get("firmware").map(|_| text(fields, "firmware"));
            reading.vendor_app = fields.get("vendorApp").and_then(Value::as_bool).unwrap_or(false);
            assert_eq!(has_settings(&reading), case["has"].as_bool().unwrap(), "{fields}");
        }
    }

    #[test]
    fn a_picture_stored_under_the_old_key_is_still_found() {
        let name = "Rampage Çakır Kulaklık";
        let mut cards = Cards::from([("rampageakrkulaklk".to_owned(), "old".to_owned())]);
        assert_eq!(card_picture(&cards, name), Some("old"));
        cards.insert("rampageçakırkulaklık".to_owned(), "new".to_owned());
        assert_eq!(card_picture(&cards, name), Some("new"));
    }

    #[test]
    fn names_and_levels_match_the_dashboard() {
        let mut mouse = device("PRO X2", 78);
        assert_eq!(identity(&mouse), "Logitech PRO X2");
        assert_eq!(image_key("Logitech PRO X2"), "logitechprox2");
        assert_eq!(level_text(&mouse), "78%");
        mouse.charging = true;
        mouse.percent_range = Some([70, 80]);
        assert_eq!(level_text(&mouse), "~78%");
        mouse.model = "USB Receiver".into();
        mouse.device_id = "046d:c54d".into();
        assert_eq!(identity(&mouse), "046d:c54d");
    }
}
