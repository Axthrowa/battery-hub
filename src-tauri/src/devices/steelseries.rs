// Copyright (c) 2026 AxthrowA. All rights reserved.
//! SteelSeries wireless peripherals (mice, headsets, keyboards) — VID 0x1038.

use super::hid;
use super::{Brand, DeviceKind, DeviceReading, RANK_VENDOR};
use hidapi::HidDevice;
use std::ffi::CString;

pub const STEELSERIES_VID: u16 = 0x1038;

/// Query battery from SteelSeries device via feature report / query frame
fn query_steelseries_battery(dev: &HidDevice) -> Option<(u8, bool)> {
    // 1. Probe common SteelSeries battery query frames
    // Frame A: [0x00, 0xB0] (Aerox / Rival / Prime mice battery query)
    let mut probe_a = [0u8; 64];
    probe_a[0] = 0x00;
    probe_a[1] = 0xB0;
    if dev.send_feature_report(&probe_a).is_ok() || dev.write(&probe_a).is_ok() {
        let mut resp = [0u8; 64];
        if let Ok(n) = dev.get_feature_report(&mut resp) {
            if n >= 3 && (1..=100).contains(&resp[2]) {
                return Some((resp[2], resp.get(3).map(|&c| c != 0).unwrap_or(false)));
            }
        }
    }

    // Frame B: [0x06, 0x18] (Arctis series headsets)
    let mut probe_b = [0u8; 32];
    probe_b[0] = 0x06;
    probe_b[1] = 0x18;
    if dev.write(&probe_b).is_ok() {
        let mut resp = [0u8; 32];
        if let Ok(n) = dev.read_timeout(&mut resp, 50) {
            if n >= 3 && (1..=100).contains(&resp[2]) {
                return Some((resp[2], resp.get(3).map(|&c| c != 0).unwrap_or(false)));
            }
        }
    }

    // Frame C: Read feature reports 0x00, 0x06, 0x02, 0x01 directly
    for report_id in [0x00, 0x06, 0x02, 0x01] {
        let mut buf = [0u8; 64];
        buf[0] = report_id;
        if let Ok(n) = dev.get_feature_report(&mut buf) {
            if n >= 4 {
                for &val in buf.iter().take(4).skip(1) {
                    if (1..=100).contains(&val) && (val % 5 == 0 || val > 10) {
                        return Some((val, false));
                    }
                }
            }
        }
    }

    None
}

pub fn read_all() -> Vec<DeviceReading> {
    let devices: Vec<(CString, u16, String, String, u16, u16)> = match hid::with_api(|api| {
        api.device_list()
            .filter(|d| d.vendor_id() == STEELSERIES_VID)
            .map(|d| {
                let prod = d
                    .product_string()
                    .unwrap_or("SteelSeries Device")
                    .trim()
                    .to_string();
                let transport = hid::transport_label(d).to_string();
                (
                    d.path().to_owned(),
                    d.product_id(),
                    prod,
                    transport,
                    d.usage_page(),
                    d.usage(),
                )
            })
            .collect()
    }) {
        Ok(v) => v,
        Err(_) => return Vec::new(),
    };

    if devices.is_empty() {
        return Vec::new();
    }

    let mut out = Vec::new();
    let _ = hid::with_api(|api| {
        for (path, pid, product, transport, usage_page, usage) in &devices {
            let Ok(dev) = api.open_path(path) else {
                continue;
            };
            if let Some((percent, charging)) = query_steelseries_battery(&dev) {
                let name = if product.is_empty() || product == "SteelSeries Device" {
                    "SteelSeries Wireless Device".to_string()
                } else {
                    product.clone()
                };
                if !out.iter().any(|d: &DeviceReading| d.product == name) {
                    let kind = DeviceKind::infer(*usage_page, *usage, &name);
                    out.push(
                        DeviceReading::ok(
                            Brand::new("steelseries"),
                            name,
                            transport.clone(),
                            percent,
                            charging,
                        )
                        .ranked(RANK_VENDOR)
                        .measured_on(STEELSERIES_VID, *pid)
                        .of_kind(kind),
                    );
                }
            }
        }
    });

    out
}
