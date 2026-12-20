// Copyright (c) 2026 AxthrowA. All rights reserved.
//! DPI and report rate of Razer mice over the long-standing OpenRazer
//! protocol: 90-byte feature reports carrying a transaction ID, a command
//! class and ID, up to 80 argument bytes and an XOR checksum.
//!
//! This path is built from that published protocol, not proven on Razer
//! hardware here, so it is guarded twice: a mouse is only written after it has
//! answered the matching GET with a success status and the command echoed, and
//! its config is marked unverified for the window to say so. Only the four
//! commands below are ever sent, with the transaction ID `razer.rs` has for
//! the model, and never to a headset.

use super::hid::{self, RAZER_VID};
use super::mouse::{self, MouseChange, MouseConfig};
use super::hid::HidDevice;
use super::razer;
use super::target::Target;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

const FRAME_LEN: usize = 91;
const CRC_AT: usize = 89;

const CLASS_STANDARD: u8 = 0x00;
const CLASS_SENSOR: u8 = 0x04;
const CMD_SET_RATE: u8 = 0x05;
const CMD_GET_RATE: u8 = 0x85;
const CMD_SET_DPI: u8 = 0x05;
const CMD_GET_DPI: u8 = 0x85;

/// The variable store, which the mouse keeps across power cycles.
const VARSTORE: u8 = 0x01;

const RATE_CODES: [(u16, u8); 3] = [(1000, 0x01), (500, 0x02), (125, 0x08)];

/// Every Razer sensor of the last decade reaches this; higher is only offered
/// once the mouse itself has been seen set above it.
const SAFE_MAX_DPI: u16 = 16_000;

const CONFIG_TTL: Duration = Duration::from_secs(30);

/// Before the read-back is repeated; the mouse may still be taking a change over.
const READ_BACK_PAUSE: Duration = Duration::from_millis(800);
const SILENT: &str = "the mouse did not answer after the change";

fn frame(tid: u8, class: u8, id: u8, size: u8, args: &[u8]) -> [u8; FRAME_LEN] {
    // Byte 0 is the report ID; the OpenRazer struct starts at byte 1.
    let mut buf = [0u8; FRAME_LEN];
    buf[2] = tid;
    buf[6] = size;
    buf[7] = class;
    buf[8] = id;
    for (slot, byte) in buf.iter_mut().skip(9).zip(args) {
        *slot = *byte;
    }
    buf[CRC_AT] = buf[3..CRC_AT].iter().fold(0u8, |crc, b| crc ^ b);
    buf
}

/// Send one frame and wait for the mouse to report it done. Busy is never
/// enough here: neither a setting read nor one written may be a guess.
fn transact(dev: &HidDevice, within: Duration, req: &[u8; FRAME_LEN]) -> Option<[u8; FRAME_LEN]> {
    dev.send_feature_report(req).ok()?;
    razer::openrazer_reply(dev, req, within, false)
}

fn read_dpi(dev: &HidDevice, within: Duration, tid: u8) -> Option<u16> {
    let reply = transact(dev, within, &frame(tid, CLASS_SENSOR, CMD_GET_DPI, 0x07, &[VARSTORE]))?;
    let x = u16::from_be_bytes([reply[10], reply[11]]);
    (x != 0).then_some(x)
}

fn read_rate(dev: &HidDevice, within: Duration, tid: u8) -> Option<u16> {
    let reply = transact(dev, within, &frame(tid, CLASS_STANDARD, CMD_GET_RATE, 0x01, &[]))?;
    RATE_CODES.iter().find(|(_, c)| *c == reply[9]).map(|(hz, _)| *hz)
}

/// Settings read from each product, and when; `None` has the next poll ask.
type ReadConfigs = HashMap<u16, (MouseConfig, Option<Instant>)>;

fn config_cache() -> &'static Mutex<ReadConfigs> {
    static CACHE: OnceLock<Mutex<ReadConfigs>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The highest DPI each product has reported, `dpi` included. A game profile
/// that lowers a mouse must still be able to put it back.
/// shortcut: kept in memory, so after a restart only the DPI held now counts;
/// store it when a mouse has to be raised again across restarts.
fn highest_shown(product_id: u16, dpi: u16) -> u16 {
    static SHOWN: Mutex<BTreeMap<u16, u16>> = Mutex::new(BTreeMap::new());
    let mut shown = SHOWN.lock().unwrap_or_else(|e| e.into_inner());
    let highest = shown.entry(product_id).or_insert(dpi);
    *highest = dpi.max(*highest);
    *highest
}

/// The highest DPI offered to a mouse that has shown `current`.
fn ceiling(current: u16) -> u16 {
    current.max(SAFE_MAX_DPI)
}

fn read_config(dev: &HidDevice, product_id: u16, tid: u8) -> Option<MouseConfig> {
    let within = razer::openrazer_wait(product_id);
    let dpi = read_dpi(dev, within, tid)?;
    let polling_hz = read_rate(dev, within, tid);
    Some(MouseConfig {
        target: format!("razer:{product_id:04x}"),
        dpi: Some(dpi),
        stage: None,
        stages: Vec::new(),
        dpi_ranges: vec![[100, ceiling(highest_shown(product_id, dpi)), 50]],
        polling_hz,
        polling_choices: if polling_hz.is_some() { vec![125, 500, 1000] } else { Vec::new() },
        volatile: false,
        verified: false,
        buttons: Vec::new(),
    })
}

/// Settings for a Razer device on an already-open collection, cached briefly.
/// `battery_id` is the one `razer::openrazer_target_id` gives for it. Devices
/// that do not answer the DPI query (keyboards) get `None`.
pub fn mouse_config(dev: &HidDevice, product_id: u16, battery_id: u8) -> Option<MouseConfig> {
    let cached = config_cache().lock().unwrap_or_else(|e| e.into_inner()).get(&product_id).cloned();
    if let Some((config, read_at)) = &cached {
        if read_at.is_some_and(|at| at.elapsed() < CONFIG_TTL) {
            return Some(config.clone());
        }
    }
    match read_config(dev, product_id, razer::openrazer_settings_id(product_id, battery_id)) {
        Some(config) => {
            remember(product_id, &Ok(config.clone()));
            Some(config)
        }
        None => cached.map(|(config, _)| config),
    }
}

/// Send a change that `mouse::validate` has accepted against `current`, then
/// read the mouse back so the caller shows what it actually holds.
fn write(
    dev: &HidDevice,
    product_id: u16,
    tid: u8,
    current: &MouseConfig,
    change: &MouseChange,
) -> Result<MouseConfig, String> {
    let within = razer::openrazer_wait(product_id);
    if let Some(dpi) = change.dpi {
        let [hi, lo] = dpi.to_be_bytes();
        transact(dev, within, &frame(tid, CLASS_SENSOR, CMD_SET_DPI, 0x07, &[VARSTORE, hi, lo, hi, lo, 0, 0]))
            .ok_or("the DPI was refused")?;
    }
    if let Some(hz) = change.polling_hz {
        let code = RATE_CODES.iter().find(|(h, _)| *h == hz).map(|(_, c)| *c).ok_or("unsupported rate")?;
        transact(dev, within, &frame(tid, CLASS_STANDARD, CMD_SET_RATE, 0x01, &[code]))
            .ok_or("the report rate was refused")?;
    }
    read_back(dev, product_id, tid, current, change).or_else(|_| {
        thread::sleep(READ_BACK_PAUSE);
        read_back(dev, product_id, tid, current, change)
    })
}

/// What the mouse holds after `change`, or how that differs from it.
fn read_back(
    dev: &HidDevice,
    product_id: u16,
    tid: u8,
    current: &MouseConfig,
    change: &MouseChange,
) -> Result<MouseConfig, String> {
    let updated = read_config(dev, product_id, tid).ok_or(SILENT)?;
    let verb = |same| if same { "kept" } else { "went to" };
    let mut differs = Vec::new();
    if let (Some(dpi), Some(held)) = (change.dpi, updated.dpi) {
        if held != dpi {
            differs.push(format!("{} {held} DPI", verb(current.dpi == Some(held))));
        }
    }
    if let Some(hz) = change.polling_hz {
        let held = updated.polling_hz.ok_or(SILENT)?;
        if held != hz {
            differs.push(format!("{} {held} Hz", verb(current.polling_hz == Some(held))));
        }
    }
    if !differs.is_empty() {
        return Err(format!("the mouse {}", differs.join(" and ")));
    }
    Ok(updated)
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

pub fn apply(product_id: u16, change: &MouseChange) -> Result<MouseConfig, String> {
    let found: Vec<_> = hid::with_api(|api| {
        api.device_list()
            .filter(|d| d.vendor_id() == RAZER_VID && d.product_id() == product_id)
            .filter_map(|d| {
                let battery_id = razer::openrazer_target_id(&Target::from(d), true)?;
                Some((d.path().to_owned(), razer::openrazer_settings_id(product_id, battery_id)))
            })
            .collect()
    })?;
    // The control endpoint is whichever collection answers the GET.
    for (path, tid) in found {
        let dev = match hid::open(&path) {
            Ok(dev) => dev,
            Err(e) if e == hid::BUSY => return Err(e),
            Err(_) => continue,
        };
        let Some(current) = read_config(&dev, product_id, tid) else {
            continue;
        };
        mouse::validate(&current, change)?;
        let written = write(&dev, product_id, tid, &current, change);
        remember(product_id, &written);
        return written;
    }
    Err("the mouse did not answer; is it awake?".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_layout_and_checksum() {
        let f = frame(0x1F, CLASS_SENSOR, CMD_GET_DPI, 0x07, &[VARSTORE]);
        assert_eq!((f[0], f[1], f[2], f[6], f[7], f[8], f[9]), (0, 0, 0x1F, 0x07, 0x04, 0x85, 0x01));
        assert_eq!(f[CRC_AT], 0x07 ^ 0x04 ^ 0x85 ^ 0x01, "XOR of bytes 3..=88, transaction ID excluded");
        assert_eq!(f[90], 0);
    }

    #[test]
    fn dpi_write_sets_both_axes_in_the_varstore() {
        let f = frame(0x3F, CLASS_SENSOR, CMD_SET_DPI, 0x07, &[VARSTORE, 0x06, 0x40, 0x06, 0x40, 0, 0]);
        assert_eq!(&f[9..16], &[0x01, 0x06, 0x40, 0x06, 0x40, 0, 0]);
        assert_eq!(u16::from_be_bytes([f[10], f[11]]), 1600);
    }

    #[test]
    fn a_mouse_is_never_offered_more_than_it_has_shown() {
        assert_eq!(ceiling(800), 16_000);
        assert_eq!(ceiling(26_000), 26_000);
    }

    /// Answers reads with each DPI in turn, staying on the last one. A read
    /// that comes to a 0 is left unanswered.
    fn showing(dpis: &'static [u16]) -> (HidDevice, crate::devices::hid::Sent) {
        let mut dpis = dpis.iter();
        let mut dpi = 0;
        HidDevice::fake(move |frame| {
            let mut reply = frame.to_vec();
            reply[1] = OK;
            if (frame[7], frame[8]) == (CLASS_SENSOR, CMD_GET_DPI) {
                dpi = *dpis.next().unwrap_or(&dpi);
                reply[10..12].copy_from_slice(&dpi.to_be_bytes());
                return (dpi != 0).then_some(reply);
            }
            Some(reply)
        })
    }

    #[test]
    fn one_late_read_back_is_not_a_failed_change() {
        let sets = |sent: &crate::devices::hid::Sent| commands(sent).iter().filter(|c| **c == (CLASS_SENSOR, CMD_SET_DPI)).count();
        let silent = "the mouse did not answer after the change";
        // The first read is the one before the change.
        for (shown, expected) in [
            (&[800, 800, 1600][..], Ok(Some(1600))),
            (&[800, 0, 1600], Ok(Some(1600))),
            (&[800, 800, 800, 1600], Err("the mouse kept 800 DPI".to_string())),
            (&[800, 0, 0, 1600], Err(silent.to_string())),
        ] {
            let (dev, sent) = showing(shown);
            let current = read_config(&dev, PID, table_id()).unwrap();
            let change = MouseChange { dpi: Some(1600), ..Default::default() };
            let written = write(&dev, PID, table_id(), &current, &change);
            assert_eq!(written.map(|config| config.dpi), expected, "{shown:?}");
            assert_eq!(sets(&sent), 1, "only the reading is repeated: {shown:?}");
        }
    }

    #[test]
    fn a_poll_asks_for_settings_with_the_settings_id() {
        let (dev, sent) = mouse(true, |_, _| OK); // answers 0x3F alone
        let config = mouse_config(&dev, 0x006F, 0x1F).expect("a Lancehead Wireless, whose battery is asked with 0x1F");
        assert_eq!(config.dpi, Some(800));
        assert!(sent.lock().unwrap().iter().all(|frame| frame[2] == 0x3F));
    }

    #[test]
    fn a_lowered_mouse_is_still_offered_the_dpi_it_came_from() {
        // In no table, so no other test shares what these have shown.
        let (high, low) = (0xFFF2, 0xFFF3);
        let top = |dev: &HidDevice, pid| read_config(dev, pid, 0x3F).unwrap().dpi_ranges[0][1];
        let (dev, _) = showing(&[26_000, 800]);
        assert_eq!(top(&dev, high), 26_000);
        assert_eq!(top(&dev, high), 26_000, "now at 800, as a game profile leaves it");
        assert_eq!(top(&showing(&[800]).0, low), 16_000, "another model never showed more");
    }

    #[test]
    fn only_what_the_mouse_reported_raises_the_ceiling() {
        let pid = 0xFFF4; // in no table, as above
        let (dev, _) = mouse(false, |_, _| OK);
        let current = read_config(&dev, pid, 0x3F).unwrap();
        let change = MouseChange { dpi: Some(26_000), ..Default::default() };
        assert!(write(&dev, pid, 0x3F, &current, &change).is_err());
        assert_eq!(read_config(&dev, pid, 0x3F).unwrap().dpi_ranges, vec![[100, 16_000, 50]]);
    }

    #[test]
    fn a_mouse_that_goes_its_own_way_is_said_to_hold_what_it_holds() {
        let (dev, _) = showing(&[800, 10_000]);
        let current = read_config(&dev, 0xFFF5, 0x3F).unwrap();
        let change = MouseChange { dpi: Some(16_000), ..Default::default() };
        assert_eq!(write(&dev, 0xFFF5, 0x3F, &current, &change), Err("the mouse went to 10000 DPI".into()));
    }

    /// A DeathAdder V2 Pro, which is asked with 0x3F.
    const PID: u16 = 0x007D;

    fn table_id() -> u8 {
        let mouse = Target {
            vendor_id: RAZER_VID,
            product_id: PID,
            interface: 0,
            usage_page: 0x0001,
            usage: 2,
            product: "Razer DeathAdder V2 Pro",
        };
        razer::openrazer_target_id(&mouse, true).unwrap()
    }

    /// Holds 800 DPI at 1000 Hz and answers the table's id alone. `status`
    /// gives its status for a class and command; a SET it answers with success
    /// is taken over only when it `takes` them.
    fn mouse(takes: bool, status: impl Fn(u8, u8) -> u8 + Send + 'static) -> (HidDevice, crate::devices::hid::Sent) {
        let (mut dpi, mut rate) = ([0x03, 0x20], 0x01);
        HidDevice::fake(move |frame| {
            if frame[2] != 0x3F {
                return None;
            }
            let mut reply = frame.to_vec();
            reply[1] = status(frame[7], frame[8]);
            match (frame[7], frame[8]) {
                (CLASS_SENSOR, CMD_GET_DPI) => reply[10..12].copy_from_slice(&dpi),
                (CLASS_STANDARD, CMD_GET_RATE) => reply[9] = rate,
                (CLASS_SENSOR, CMD_SET_DPI) if takes => dpi = [frame[10], frame[11]],
                (CLASS_STANDARD, CMD_SET_RATE) if takes => rate = frame[9],
                _ => {}
            }
            Some(reply)
        })
    }

    const OK: u8 = 0x02;
    const BUSY: u8 = 0x01;

    fn commands(sent: &crate::devices::hid::Sent) -> Vec<(u8, u8)> {
        sent.lock().unwrap().iter().map(|frame| (frame[7], frame[8])).collect()
    }

    #[test]
    fn a_mouse_is_asked_with_the_id_of_its_model_only() {
        let (dev, sent) = mouse(true, |_, _| OK);
        let config = read_config(&dev, PID, table_id()).unwrap();
        assert_eq!((config.dpi, config.polling_hz), (Some(800), Some(1000)));
        assert_eq!(config.dpi_ranges, vec![[100, 16_000, 50]]);
        assert_eq!(commands(&sent), [(CLASS_SENSOR, CMD_GET_DPI), (CLASS_STANDARD, CMD_GET_RATE)]);
        assert!(sent.lock().unwrap().iter().all(|frame| frame[2] == 0x3F), "no other id is guessed at");
    }

    #[test]
    fn a_change_is_read_back() {
        let (dev, _) = mouse(true, |_, _| OK);
        let change = MouseChange { dpi: Some(1600), polling_hz: Some(500), ..Default::default() };
        let updated = write(&dev, PID, table_id(), &read_config(&dev, PID, table_id()).unwrap(), &change).unwrap();
        assert_eq!((updated.dpi, updated.polling_hz), (Some(1600), Some(500)));
    }

    #[test]
    fn a_mouse_that_kept_its_old_value_is_an_error() {
        for (dpi, polling_hz, kept) in [
            (Some(1600), None, "the mouse kept 800 DPI"),
            (Some(800), Some(500), "the mouse kept 1000 Hz"),
            (Some(1600), Some(500), "the mouse kept 800 DPI and kept 1000 Hz"),
        ] {
            let (dev, _) = mouse(false, |_, _| OK);
            let change = MouseChange { dpi, polling_hz, ..Default::default() };
            assert_eq!(write(&dev, PID, table_id(), &read_config(&dev, PID, table_id()).unwrap(), &change), Err(kept.into()));
        }
    }

    #[test]
    fn busy_is_neither_a_reading_nor_a_change_made() {
        // Busy for good, with the frame echoed and a value where one belongs.
        let (dev, _) = mouse(true, |_, _| BUSY);
        assert_eq!(read_config(&dev, PID, table_id()), None);
        let (dev, sent) = mouse(true, |_, id| if id == CMD_SET_DPI { BUSY } else { OK });
        let change = MouseChange { dpi: Some(1600), ..Default::default() };
        assert_eq!(write(&dev, PID, table_id(), &read_config(&dev, PID, table_id()).unwrap(), &change), Err("the DPI was refused".into()));
        assert_eq!(commands(&sent).last(), Some(&(CLASS_SENSOR, CMD_SET_DPI)), "not read back");
    }

    #[test]
    fn a_rate_that_does_not_read_back_is_silence_not_a_refusal() {
        let (dev, _) = mouse(true, |class, id| if (class, id) == (CLASS_STANDARD, CMD_GET_RATE) { 0x04 } else { OK });
        let change = MouseChange { polling_hz: Some(500), ..Default::default() };
        assert_eq!(write(&dev, PID, table_id(), &read_config(&dev, PID, table_id()).unwrap(), &change), Err("the mouse did not answer after the change".into()));
    }

    #[test]
    fn a_failed_change_has_the_next_poll_ask_the_mouse() {
        let pid = 0xFFF1; // in no table, so no other test shares its cache entry
        let (dev, sent) = mouse(true, |_, _| OK);
        let asked = || sent.lock().unwrap().len();
        let held = mouse_config(&dev, pid, 0x3F).unwrap();
        let once = asked();
        mouse_config(&dev, pid, 0x3F).unwrap();
        assert_eq!(asked(), once, "trusted for a while");
        remember(pid, &Err("the mouse kept 800 DPI".into()));
        assert_eq!(mouse_config(&dev, pid, 0x3F), Some(held.clone()));
        assert!(asked() > once, "part of the change may be on the mouse");
        remember(pid, &Err("the mouse kept 800 DPI".into()));
        let (silent, _) = HidDevice::fake(|_| None);
        assert_eq!(mouse_config(&silent, pid, 0x3F), Some(held), "the last settings stay until it answers");
    }
}
