// Copyright (c) 2026 AxthrowA. All rights reserved.
//! DPI and report rate of Razer mice over the long-standing OpenRazer
//! protocol: 90-byte feature reports carrying a transaction ID, a command
//! class and ID, up to 80 argument bytes and an XOR checksum.
//!
//! This path is built from that published protocol, not proven on Razer
//! hardware here, so it is guarded twice: a mouse is only written after it has
//! answered the matching GET with a success status and the command echoed, and
//! its config is marked unverified for the window to say so. Only the four
//! commands below are ever sent.

use super::hid::{self, RAZER_VID};
use super::mouse::{self, MouseChange, MouseConfig};
use super::hid::HidDevice;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

const FRAME_LEN: usize = 91;
const CRC_AT: usize = 89;

/// Devices differ in the transaction ID they answer to; these cover them.
const TRANSACTION_IDS: [u8; 3] = [0x1F, 0x3F, 0xFF];

const STATUS_BUSY: u8 = 0x01;
const STATUS_OK: u8 = 0x02;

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
/// once the mouse itself is already set above it.
const SAFE_MAX_DPI: u16 = 16_000;
const HIGH_MAX_DPI: u16 = 30_000;

const CONFIG_TTL: Duration = Duration::from_secs(30);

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

fn transact(dev: &HidDevice, tid: u8, class: u8, id: u8, size: u8, args: &[u8]) -> Option<[u8; FRAME_LEN]> {
    dev.send_feature_report(&frame(tid, class, id, size, args)).ok()?;
    for _ in 0..6 {
        thread::sleep(Duration::from_millis(4));
        let mut reply = [0u8; FRAME_LEN];
        dev.get_feature_report(&mut reply).ok()?;
        match reply[1] {
            STATUS_BUSY => continue,
            STATUS_OK if reply[2] == tid && reply[7] == class && reply[8] == id => return Some(reply),
            _ => return None,
        }
    }
    None
}

fn read_dpi(dev: &HidDevice, tid: u8) -> Option<u16> {
    let reply = transact(dev, tid, CLASS_SENSOR, CMD_GET_DPI, 0x07, &[VARSTORE])?;
    let x = u16::from_be_bytes([reply[10], reply[11]]);
    (x != 0).then_some(x)
}

fn read_rate(dev: &HidDevice, tid: u8) -> Option<u16> {
    let reply = transact(dev, tid, CLASS_STANDARD, CMD_GET_RATE, 0x01, &[])?;
    RATE_CODES.iter().find(|(_, c)| *c == reply[9]).map(|(hz, _)| *hz)
}

/// Transaction ID each product answered with.
fn transaction_ids() -> &'static Mutex<HashMap<u16, u8>> {
    static IDS: OnceLock<Mutex<HashMap<u16, u8>>> = OnceLock::new();
    IDS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn config_cache() -> &'static Mutex<HashMap<u16, (MouseConfig, Instant)>> {
    static CACHE: OnceLock<Mutex<HashMap<u16, (MouseConfig, Instant)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn read_config(dev: &HidDevice, product_id: u16) -> Option<MouseConfig> {
    let known = transaction_ids().lock().unwrap_or_else(|e| e.into_inner()).get(&product_id).copied();
    let candidates: Vec<u8> = known.map(|t| vec![t]).unwrap_or_else(|| TRANSACTION_IDS.to_vec());
    for tid in candidates {
        let Some(dpi) = read_dpi(dev, tid) else {
            continue;
        };
        transaction_ids()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(product_id, tid);
        let max = if dpi > SAFE_MAX_DPI { HIGH_MAX_DPI } else { SAFE_MAX_DPI };
        let polling_hz = read_rate(dev, tid);
        return Some(MouseConfig {
            target: format!("razer:{product_id:04x}"),
            dpi: Some(dpi),
            stage: None,
            stages: Vec::new(),
            dpi_ranges: vec![[100, max, 50]],
            polling_hz,
            polling_choices: if polling_hz.is_some() { vec![125, 500, 1000] } else { Vec::new() },
            volatile: false,
            verified: false,
            buttons: Vec::new(),
        });
    }
    None
}

/// Settings for a Razer device on an already-open collection, cached briefly.
/// Devices that do not answer the DPI query (headsets, keyboards) get `None`.
pub fn mouse_config(dev: &HidDevice, product_id: u16) -> Option<MouseConfig> {
    let cached = config_cache().lock().unwrap_or_else(|e| e.into_inner()).get(&product_id).cloned();
    if let Some((config, at)) = &cached {
        if at.elapsed() < CONFIG_TTL {
            return Some(config.clone());
        }
    }
    match read_config(dev, product_id) {
        Some(config) => {
            config_cache()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(product_id, (config.clone(), Instant::now()));
            Some(config)
        }
        None => cached.map(|(config, _)| config),
    }
}

fn write(dev: &HidDevice, tid: u8, change: &MouseChange) -> Result<(), String> {
    if let Some(dpi) = change.dpi {
        let [hi, lo] = dpi.to_be_bytes();
        transact(dev, tid, CLASS_SENSOR, CMD_SET_DPI, 0x07, &[VARSTORE, hi, lo, hi, lo, 0, 0])
            .ok_or("the DPI was refused")?;
    }
    if let Some(hz) = change.polling_hz {
        let code = RATE_CODES.iter().find(|(h, _)| *h == hz).map(|(_, c)| *c).ok_or("unsupported rate")?;
        transact(dev, tid, CLASS_STANDARD, CMD_SET_RATE, 0x01, &[code]).ok_or("the report rate was refused")?;
    }
    Ok(())
}

pub fn apply(product_id: u16, change: &MouseChange) -> Result<MouseConfig, String> {
    hid::with_api(|api| {
        let paths: Vec<_> = api
            .device_list()
            .filter(|d| d.vendor_id() == RAZER_VID && d.product_id() == product_id)
            .map(|d| d.path().to_owned())
            .collect();
        // The control endpoint is whichever collection answers the GET.
        for path in paths {
            let Ok(dev) = api.open_path(&path).map(HidDevice::from) else {
                continue;
            };
            let Some(current) = read_config(&dev, product_id) else {
                continue;
            };
            mouse::validate(&current, change)?;
            let tid = transaction_ids()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&product_id)
                .copied()
                .ok_or("the mouse did not answer")?;
            write(&dev, tid, change)?;
            let updated = read_config(&dev, product_id).ok_or("the mouse did not answer after the change")?;
            config_cache()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(product_id, (updated.clone(), Instant::now()));
            return Ok(updated);
        }
        Err("the mouse did not answer; is it awake?".to_string())
    })?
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
}
