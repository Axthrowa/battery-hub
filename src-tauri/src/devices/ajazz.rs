// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Ajazz 2.4G 8K (VID=0x3151 PID=0x5007) battery via vendor status report.
//!
//! 1. Open collection usage_page=0xFFFF usage=0x02 (MI_02)
//! 2. SET_FEATURE `[0x00, 0xF7, …]` — wakes 2.4 GHz telemetry
//! 3. Wait ~50–80 ms
//! 4. GET_FEATURE report `0x05` → `05 00 00 NN 01 LL …`
//!
//! `NN` is the percentage and `LL` says whether the mouse is on the link — see
//! `parse_report05`, which is also where the byte that was long mistaken for a
//! charging flag is explained.

use super::ajazz_config;
use super::mouse::{self, MouseChange, MouseConfig};
use super::hid::{self, AJAZZ_VIDS};
use super::target::Target;
use super::{quiet, Brand, DeviceReading};
use hidapi::DeviceInfo;
use super::hid::HidDevice;
use std::cmp::Reverse;
use std::collections::HashMap;
use std::ffi::CString;
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

/// Settings with when they were read; `None` once a failed change has put them
/// in doubt.
type ReadConfig = (MouseConfig, Option<Instant>);

/// Last sensor settings per product ID.
fn config_cache() -> &'static Mutex<HashMap<u16, ReadConfig>> {
    static CACHE: OnceLock<Mutex<HashMap<u16, ReadConfig>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Products that answered mouse commands directly — wired mice with no
/// receiver in between — so they are never sent through the relay.
fn direct_products() -> &'static Mutex<std::collections::HashSet<u16>> {
    static DIRECT: OnceLock<Mutex<std::collections::HashSet<u16>>> = OnceLock::new();
    DIRECT.get_or_init(|| Mutex::new(std::collections::HashSet::new()))
}

/// Whether commands for this product go through the 2.4 GHz relay.
fn via_receiver(product_id: u16) -> bool {
    !cable_mouse(product_id)
        && !direct_products()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(&product_id)
}

/// Receivers relay mouse commands, so one must never be taken for a wired
/// mouse and switched to direct addressing after a missed battery poll.
fn looks_like_receiver(product_id: u16, product: &str) -> bool {
    let name = product.to_ascii_lowercase();
    matches!(product_id, 0x5007 | 0x5008)
        || name.contains("2.4g")
        || name.contains("receiver")
        || name.contains("dongle")
}

/// Settings of a mouse on its own cable with no battery to read: asked
/// directly, and only kept when it answers with the command echoed, so a
/// receiver or a keyboard on the same chip yields nothing.
fn wired_config(dev: &HidDevice, product_id: u16) -> Option<MouseConfig> {
    let config = ajazz_config::read_config(dev, false, product_id)?;
    direct_products()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(product_id);
    config_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(product_id, (config.clone(), Some(Instant::now())));
    Some(config)
}

/// The mouse's DPI and report rate, re-read only when the last read is old.
/// A failed read keeps showing the previous one rather than blanking it.
fn mouse_config(dev: &HidDevice, product_id: u16) -> Option<MouseConfig> {
    let mut cache = config_cache().lock().unwrap_or_else(|e| e.into_inner());
    let cached = cache.get(&product_id).cloned();
    if !ajazz_config::is_stale(cached.as_ref().and_then(|(_, at)| *at)) {
        return cached.map(|(config, _)| config);
    }
    match ajazz_config::read_config(dev, via_receiver(product_id), product_id) {
        Some(config) => {
            cache.insert(product_id, (config.clone(), Some(Instant::now())));
            Some(config)
        }
        None => cached.map(|(config, _)| config),
    }
}

const RELINK_ATTEMPTS: u32 = 5;
const RELINK_WAIT: Duration = Duration::from_millis(800);

/// Whether this model's settings can be changed at all.
pub fn changeable(product_id: u16) -> Result<(), String> {
    if !ajazz_config::writable(product_id) {
        return Err("this mouse model is not known well enough to change its settings".into());
    }
    Ok(())
}

/// Change a mouse's DPI or report rate. The mouse is read fresh first, so the
/// change is checked against what it holds now, and read again afterwards.
pub fn apply(product_id: u16, change: &MouseChange) -> Result<MouseConfig, String> {
    changeable(product_id)?;
    let path = hid::with_api(|api| {
        api.device_list()
            .filter(|d| writes_to(&Target::from(*d)) && d.product_id() == product_id)
            .max_by_key(|d| device_score(d))
            .map(|d| d.path().to_owned())
    })?
    .ok_or("the mouse is not connected")?;
    let dev = hid::open(&path)?;
    let via_receiver = via_receiver(product_id);
    // A rate change makes the mouse re-link to its receiver, which takes a
    // few seconds; a second change right after it waits that out.
    let mut current = None;
    for attempt in 0..RELINK_ATTEMPTS {
        if attempt > 0 {
            thread::sleep(RELINK_WAIT);
        }
        current = ajazz_config::read_config(&dev, via_receiver, product_id);
        if current.is_some() {
            break;
        }
    }
    let current = current.ok_or("the mouse did not answer; is it awake?")?;
    mouse::validate(&current, change)?;
    let written = ajazz_config::write(&dev, via_receiver, product_id, &current, change);
    remember(product_id, &written);
    written
}

/// Part of a failed change may have reached the mouse, so the next poll asks
/// it again; until it answers, the last settings stay on the card.
fn remember(product_id: u16, written: &Result<MouseConfig, String>) {
    let mut cache = config_cache().lock().unwrap_or_else(|e| e.into_inner());
    match written {
        Ok(config) => {
            cache.insert(product_id, (config.clone(), Some(Instant::now())));
        }
        Err(_) => {
            if let Some((_, read_at)) = cache.get_mut(&product_id) {
                *read_at = None;
            }
        }
    }
}

const PRODUCT_FALLBACK: &str = "AJAZZ 2.4G 8K";

/// The 2.4 GHz receivers all report the same generic OEM product string, so
/// known models are labelled by VID/PID instead.
const KNOWN_MODELS: &[(u16, u16, &str)] = &[
    (0x3151, 0x5007, "Ajazz AJ159 Apex"),
    // The same mouse, enumerated by the cable instead of the 2.4 GHz dongle.
    (0x3151, 0x4026, "Ajazz AJ159 Apex"),
];

/// PID 0x4026 only appears while the cable is plugged into the mouse. The
/// dongle's link byte does not apply there: that byte means "not on the
/// radio", which is true for the whole time the cable is in, and dropping the
/// level made the mouse vanish for the charge the vendor's own driver still
/// shows.
fn cable_mouse(product_id: u16) -> bool {
    product_id == 0x4026
}

fn model_label(info: &DeviceInfo) -> String {
    if let Some((_, _, name)) = KNOWN_MODELS
        .iter()
        .find(|(vid, pid, _)| *vid == info.vendor_id() && *pid == info.product_id())
    {
        return (*name).to_string();
    }
    info.product_string()
        .filter(|s| !s.is_empty())
        .unwrap_or(PRODUCT_FALLBACK)
        .to_string()
}

/// Only the control collection of an Ajazz id is written to: the receivers and
/// the mouse on its cable share it, and a product name proves nothing (an
/// Ajazz-branded keyboard on a Compx receiver is not spoken to in 0xF7).
pub(super) fn writes_to(t: &Target) -> bool {
    AJAZZ_VIDS.contains(&t.vendor_id) && t.usage_page == 0xFFFF && t.usage == 0x0002
}

fn device_score(info: &DeviceInfo) -> i32 {
    let mut score = 0;
    match (info.usage_page(), info.usage()) {
        (0xFFFF, 0x0002) => score += 200,
        (0xFFFF, _) => score += 80,
        (page, _) if page >= 0xFF00 => score += 40,
        _ => {}
    }
    let path = info.path().to_string_lossy().to_ascii_lowercase();
    if path.contains("mi_02") {
        score += 30;
    }
    score
}

/// `00 00 <percent> 01 <link> 01 02`, with the leading report ID present only
/// on some reads.
///
/// The fifth byte was read as a charging flag for a long time, and it is not
/// one — it says whether the mouse is on the 2.4 GHz link. Watched across a
/// power switch it moves within seconds: `00` while the mouse is on the air,
/// `01` the moment it goes, and back to `00` when it returns, with the level
/// refreshing on the same breath.
///
/// The mistake was reasonable, because the two look alike from one angle: a
/// cable takes the mouse off the radio, so plugging one in does set the byte —
/// but so does the mouse simply falling asleep on the desk. That is where the
/// phantom came from. The receiver keeps serving the last frame it heard from
/// a mouse that has gone quiet, and every one of those frames was being read
/// as "charging", for hours at a time.
///
/// So there is no charging indicator here at all: the one state in which the
/// mouse is charging is the one state in which it is not talking. What this
/// byte gives instead is worth more — whether the level beside it describes
/// this moment or some earlier one.
fn parse_report05(buf: &[u8]) -> Option<(u8, bool)> {
    let body = if buf.first() == Some(&0x05) {
        buf.get(1..)?
    } else {
        buf
    };
    let [0, 0, percent, _, link, ..] = *body else {
        return None;
    };
    if !(1..=100).contains(&percent) {
        return None;
    }
    let on_air = link == 0;
    Some((percent, on_air))
}

/// This reader's name in `quiet`.
const READER: &str = "ajazz";

/// How often to ask in one poll: a receiver whose mouse has been off for a few
/// polls is asked once, except on one poll in five, and one answer brings the
/// retries back.
fn attempts_for(ids: (u16, u16)) -> u32 {
    if quiet::silent(&quiet::key(READER, ids.0, ids.1)) {
        1
    } else {
        4
    }
}

fn read_aj_series_battery(dev: &HidDevice, attempts: u32) -> Option<(u8, bool)> {
    for attempt in 0..attempts {
        let mut poll = [0u8; 65];
        poll[0] = 0x00;
        poll[1] = 0xF7;
        let sent = dev.send_feature_report(&poll).is_ok()
            || {
                let mut short = [0u8; 9];
                short[0] = 0x00;
                short[1] = 0xF7;
                dev.send_feature_report(&short).is_ok()
            }
            || {
                // Fallback: OUTPUT write of the same frame.
                let mut out = [0u8; 9];
                out[0] = 0x00;
                out[1] = 0xF7;
                matches!(dev.write(&out), Ok(n) if n > 0)
            };

        if !sent && attempt == 0 {
            // Still try a naked GET — sometimes telemetry is already up.
        }

        thread::sleep(Duration::from_millis(50 + attempt as u64 * 30));

        let mut buf = [0u8; 65];
        buf[0] = 0x05;
        if let Ok(n) = dev.get_feature_report(&mut buf) {
            if let Some(reading) = parse_report05(buf.get(..n.max(8)).unwrap_or(buf.as_slice())) {
                return Some(reading);
            }
        }
    }
    None
}

pub fn receiver_present() -> bool {
    hid::with_api(|api| api.device_list().any(|d| writes_to(&Target::from(d)))).unwrap_or(false)
}

pub fn read_all() -> Vec<DeviceReading> {
    // The list is copied under the shared HID lock and the receivers are
    // probed after it is let go. Paths are the OS device paths, which a later
    // re-enumeration does not invalidate.
    let listed = hid::with_api(|api| {
        let mut ranked: Vec<(i32, CString, String, u16, u16)> = api
            .device_list()
            .filter(|d| writes_to(&Target::from(*d)))
            .map(|d| {
                (
                    device_score(d),
                    d.path().to_owned(),
                    model_label(d),
                    d.vendor_id(),
                    d.product_id(),
                )
            })
            .collect();
        ranked.sort_by_key(|(score, _, _, _, _)| Reverse(*score));
        ranked
    });
    let ranked = match listed {
        Ok(ranked) => ranked,
        Err(e) => return vec![DeviceReading::failed(Brand::ajazz(), PRODUCT_FALLBACK, "", e, false)],
    };
    {
        if ranked.is_empty() {
            return vec![DeviceReading::failed(
                Brand::ajazz(),
                PRODUCT_FALLBACK,
                "",
                "No Ajazz 2.4 GHz receiver found.",
                false,
            )];
        }

        let mut out = Vec::new();
        let mut poll = quiet::Poll::new(READER);
        for (_, path, product, vid, pid) in &ranked {
            if let Ok(dev) = hid::open(path) {
                let battery = read_aj_series_battery(&dev, attempts_for((*vid, *pid)));
                let mut answered = battery.is_some();
                if let Some((percent, on_air)) = battery {
                    let brand = Brand::identify(*vid, "Ajazz", product);
                    let wired = cable_mouse(*pid);
                    if wired || on_air {
                        if !out.iter().any(|d: &DeviceReading| d.product == *product && d.ok) {
                            let mut reading = DeviceReading::ok(
                                brand,
                                product,
                                if wired { "USB" } else { "2.4 GHz" },
                                percent,
                                wired,
                            )
                            .ranked(crate::devices::RANK_VENDOR)
                            .measured_on(*vid, *pid)
                            .of_kind(crate::devices::DeviceKind::Mouse);
                            reading.mouse_config = mouse_config(&dev, *pid);
                            out.push(reading);
                        }
                    } else if !out.iter().any(|d: &DeviceReading| d.product == *product) {
                        out.push(
                            DeviceReading::failed(
                                brand,
                                product,
                                "2.4 GHz",
                                "Receiver found, but the mouse is not on the 2.4 GHz link.",
                                true,
                            )
                            .measured_on(*vid, *pid)
                            .of_kind(crate::devices::DeviceKind::Mouse),
                        );
                    }
                } else if !looks_like_receiver(*pid, product)
                    && !out.iter().any(|d: &DeviceReading| d.product == *product)
                {
                    // No battery poll answer: a wired mouse may still answer
                    // its settings directly, and deserves a card for them.
                    if let Some(config) = wired_config(&dev, *pid) {
                        answered = true;
                        let mut reading =
                            DeviceReading::without_battery(Brand::identify(*vid, "Ajazz", product), product, "USB")
                                .ranked(crate::devices::RANK_VENDOR)
                                .measured_on(*vid, *pid)
                                .of_kind(crate::devices::DeviceKind::Mouse);
                        reading.mouse_config = Some(config);
                        out.push(reading);
                    }
                }
                poll.note(*vid, *pid, answered);
            }
        }

        // The cable reading is the live cell. A dongle frame from the moment
        // the mouse left the radio must not sit beside it as a second card.
        if out.iter().any(|d| d.ok && cable_mouse(d.product_id)) {
            out.retain(|d| cable_mouse(d.product_id) || d.ok);
        }

        if out.is_empty() {
            let label = ranked
                .first()
                .map(|(_, _, product, _, _)| product.clone())
                .unwrap_or_else(|| PRODUCT_FALLBACK.to_string());
            let (vid, pid) = ranked
                .first()
                .map(|(_, _, _, v, p)| (*v, *p))
                .unwrap_or((0x3151, 0x5007));
            vec![DeviceReading::failed(
                Brand::identify(vid, "Ajazz", &label),
                label,
                "2.4 GHz",
                "Receiver found but 0xF7/0x05 battery poll failed (is the mouse on?).",
                true,
            )
            .measured_on(vid, pid)
            .of_kind(crate::devices::DeviceKind::Mouse)]
        } else {
            out
        }
    }
}

#[cfg(test)]
mod wired_tests {
    use super::*;

    #[test]
    fn receivers_are_never_taken_for_wired_mice() {
        assert!(looks_like_receiver(0x5007, "AJAZZ 2.4G 8K"));
        assert!(looks_like_receiver(0x1234, "Gaming Mouse Receiver"));
        assert!(!looks_like_receiver(0x4026, "AJ159 APEX"));
        assert!(!looks_like_receiver(0x40aa, "Wired Gaming Mouse"));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn no_panic_on_any_report() {
        for input in crate::devices::fuzz_inputs(&[&[0x05, 0x01, 0x50, 0x00]]) {
            let _ = parse_report05(&input);
        }
    }

    use super::*;

    /// Put the rate and stage back, allowing for the mouse re-linking to its
    /// receiver after a rate change.
    fn restore(pid: u16, before: &MouseConfig) -> Result<MouseConfig, String> {
        let change = MouseChange { polling_hz: before.polling_hz, stage: before.stage, ..Default::default() };
        let mut last = Err(String::new());
        for _ in 0..10 {
            last = apply(pid, &change);
            if last.is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_secs(1));
        }
        last
    }

    /// Recovery after an interrupted `ajazz_live_write`: 1000 Hz, third stage.
    #[test]
    #[ignore]
    fn ajazz_live_restore() {
        let before = MouseConfig {
            target: String::new(),
            dpi: None,
            stage: Some(2),
            stages: Vec::new(),
            dpi_ranges: Vec::new(),
            polling_hz: Some(1000),
            polling_choices: Vec::new(),
            volatile: false,
            verified: true,
            buttons: Vec::new(),
        };
        println!("restored: {:?}", restore(0x5007, &before));
    }

    /// Against real hardware, and it writes: changes the rate and the active
    /// stage, checks each by reading back, then restores what was there.
    /// `cargo test ajazz_live_write -- --ignored --nocapture --test-threads=1`
    #[test]
    #[ignore]
    fn ajazz_live_write() {
        let pid = 0x5007;
        let before = hid::with_api(|api| {
            let path = api
                .device_list()
                .filter(|d| writes_to(&Target::from(*d)) && d.product_id() == pid)
                .max_by_key(|d| device_score(d))
                .map(|d| d.path().to_owned())
                .unwrap();
            ajazz_config::read_config(&HidDevice::from(api.open_path(&path).unwrap()), true, pid)
        })
        .unwrap()
        .expect("mouse asleep?");
        println!("before: {before:?}");
        let other_rate = if before.polling_hz == Some(500) { 1000 } else { 500 };
        let other_stage = if before.stage == Some(0) { 1 } else { 0 };
        let stage_dpi = before.stages[usize::from(other_stage)];
        let new_dpi = stage_dpi + 50;

        // Rate, stage and that stage's value at once, then a second change
        // straight after (the re-link case), then everything back.
        let changed = apply(
            pid,
            &MouseChange { polling_hz: Some(other_rate), stage: Some(other_stage), dpi: Some(new_dpi), ..Default::default() },
        );
        println!("changed: {changed:?}");
        let value_back = apply(pid, &MouseChange { stage: Some(other_stage), dpi: Some(stage_dpi), ..Default::default() });
        println!("value back: {value_back:?}");
        let restored = restore(pid, &before);
        println!("restored: {restored:?}");

        let changed = changed.unwrap();
        assert_eq!(changed.polling_hz, Some(other_rate));
        assert_eq!(changed.stage, Some(other_stage));
        assert_eq!(changed.dpi, Some(new_dpi));
        let mut expected = before.stages.clone();
        expected[usize::from(other_stage)] = new_dpi;
        assert_eq!(changed.stages, expected, "only the chosen stage moved");
        assert_eq!(value_back.unwrap().stages, before.stages);
        let restored = restored.unwrap();
        assert_eq!(restored.polling_hz, before.polling_hz);
        assert_eq!(restored.stage, before.stage);
        assert_eq!(restored.stages, before.stages);
    }

    #[test]
    fn a_model_we_do_not_know_is_refused_before_any_device_is_listed() {
        let change = MouseChange { polling_hz: Some(500), ..Default::default() };
        let err = apply(0x40AA, &change).unwrap_err();
        assert!(err.contains("model"), "{err}");
    }

    #[test]
    fn a_failed_change_has_the_next_poll_ask_the_mouse() {
        let pid = 0x4026;
        let held = MouseConfig {
            target: ajazz_config::target(pid),
            dpi: Some(800),
            stage: Some(0),
            stages: vec![800],
            dpi_ranges: Vec::new(),
            polling_hz: Some(1000),
            polling_choices: Vec::new(),
            volatile: false,
            verified: true,
            buttons: Vec::new(),
        };
        let (dev, sent) = HidDevice::fake(|_| None);
        remember(pid, &Ok(held.clone()));
        assert_eq!(mouse_config(&dev, pid), Some(held.clone()));
        assert!(sent.lock().unwrap().is_empty(), "just read, so not asked again");

        remember(pid, &Err("the rate could not be sent".into()));
        assert_eq!(mouse_config(&dev, pid), Some(held), "still shown while the mouse is silent");
        assert!(!sent.lock().unwrap().is_empty(), "asked at once");
    }

    #[test]
    fn a_silent_receiver_is_asked_once_instead_of_four_times() {
        let asked = || {
            let (dev, sent) = HidDevice::fake(|_| None);
            assert_eq!(read_aj_series_battery(&dev, attempts_for((0x3151, 0x5007))), None);
            let asked = sent.lock().unwrap().len();
            asked
        };
        assert_eq!(asked(), 4);
        for _ in 0..3 {
            quiet::Poll::new(READER).note(0x3151, 0x5007, false);
        }
        assert_eq!(asked(), 1);
    }

    #[test]
    fn a_live_frame_carries_the_level() {
        let frame = [0x05, 0x00, 0x00, 0x5C, 0x01, 0x00, 0x01, 0x02];
        assert_eq!(parse_report05(&frame), Some((92, true)));
    }

    /// The same frame with the link byte set is what the receiver repeats after
    /// the mouse goes quiet — measured across a power switch, where it flipped
    /// within seconds of the mouse leaving and returning.
    #[test]
    fn the_link_byte_marks_a_frame_the_mouse_did_not_send() {
        let frame = [0x05, 0x00, 0x00, 0x5C, 0x01, 0x01, 0x01, 0x02];
        assert_eq!(parse_report05(&frame), Some((92, false)));
    }

    #[test]
    fn the_report_id_is_optional() {
        let with_id = [0x05, 0x00, 0x00, 0x5B, 0x01, 0x00, 0x01, 0x02];
        let without = [0x00, 0x00, 0x5B, 0x01, 0x00, 0x01, 0x02];
        assert_eq!(parse_report05(&with_id), parse_report05(&without));
    }

    #[test]
    fn the_cable_keeps_a_level_the_dongle_would_treat_as_asleep() {
        assert!(cable_mouse(0x4026));
        assert!(!cable_mouse(0x5007));
        let asleep = [0x05, 0x00, 0x00, 0x5B, 0x01, 0x01, 0x01, 0x02];
        let (percent, on_air) = parse_report05(&asleep).unwrap();
        assert_eq!(percent, 91);
        assert!(!on_air);
    }

    #[test]
    fn nonsense_and_short_frames_are_refused() {
        assert_eq!(parse_report05(&[0x00, 0x00, 0x5C, 0x01]), None, "too short");
        assert_eq!(
            parse_report05(&[0x00, 0x01, 0x5C, 0x01, 0x00]),
            None,
            "bad prefix"
        );
        assert_eq!(parse_report05(&[0x00, 0x00, 0x00, 0x01, 0x00]), None, "0%");
        assert_eq!(
            parse_report05(&[0x00, 0x00, 0x65, 0x01, 0x00]),
            None,
            "101%"
        );
    }
}
