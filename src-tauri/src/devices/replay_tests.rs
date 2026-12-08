// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Device reports from real machines, replayed against the decisions that
//! need no hardware: which collections are read for a battery, which brand
//! and kind each interface gets.
//!
//! Every report in `tests/fixtures/reports` is held to the general rules. A
//! report only carries descriptors, not the bytes a device sends, so a level
//! itself cannot be replayed; what can be checked is that nothing is read
//! where the descriptor promises no battery. To add a report, keep its `hid`
//! section (see the existing fixture) and add expectations below if it shows
//! a bug.

use super::hid_battery::battery_collection;
use super::hid_descriptor as desc;
use super::{Brand, DeviceKind};
use serde::Deserialize;
use std::path::PathBuf;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Report {
    hid: Vec<Interface>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Interface {
    vendor_id: String,
    product_id: String,
    manufacturer: Option<String>,
    product: Option<String>,
    usage_page: String,
    usage: String,
    interface: i32,
    report_descriptor: Option<String>,
}

impl Interface {
    fn hex(value: &str) -> u16 {
        u16::from_str_radix(value, 16).expect("hex id")
    }
    fn vendor(&self) -> u16 {
        Self::hex(&self.vendor_id)
    }
    fn product_id(&self) -> u16 {
        Self::hex(&self.product_id)
    }
    fn page(&self) -> u16 {
        Self::hex(&self.usage_page)
    }
    fn descriptor(&self) -> Vec<u8> {
        self.report_descriptor
            .as_deref()
            .unwrap_or_default()
            .split_whitespace()
            .map(|byte| u8::from_str_radix(byte, 16).expect("hex byte"))
            .collect()
    }
    fn strings(&self) -> (&str, &str) {
        (
            self.manufacturer.as_deref().unwrap_or_default(),
            self.product.as_deref().unwrap_or_default(),
        )
    }
    /// What `hid_battery::read_all` would read here: the descriptor's own
    /// battery field, or a byte scan of the collection.
    fn read_for_battery(&self) -> bool {
        desc::parse(&self.descriptor()).has_battery() || battery_collection(self.page())
    }
}

fn reports() -> Vec<(String, Report)> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/reports");
    let mut found: Vec<(String, Report)> = std::fs::read_dir(&dir)
        .expect("fixture folder")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .map(|path| {
            let name = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let text = std::fs::read_to_string(&path).expect("readable fixture");
            let report = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{name}: {e}"));
            (name, report)
        })
        .collect();
    found.sort_by(|a, b| a.0.cmp(&b.0));
    assert!(!found.is_empty(), "no reports in {}", dir.display());
    found
}

fn report(name: &str) -> Report {
    reports()
        .into_iter()
        .find(|(file, _)| file == name)
        .map(|(_, report)| report)
        .unwrap_or_else(|| panic!("missing fixture {name}"))
}

#[test]
fn no_battery_is_read_where_the_descriptor_promises_none() {
    for (name, report) in reports() {
        for hid in &report.hid {
            let layout = desc::parse(&hid.descriptor());
            if layout.has_battery() {
                continue;
            }
            assert!(
                !hid.read_for_battery(),
                "{name}: {}:{} page {:04x} has no battery field but would be scanned",
                hid.vendor_id,
                hid.product_id,
                hid.page(),
            );
        }
    }
}

#[test]
fn no_windows_class_name_becomes_a_brand() {
    for (name, report) in reports() {
        for hid in &report.hid {
            let (manufacturer, product) = hid.strings();
            let label = Brand::identify(hid.vendor(), manufacturer, product).label();
            let lower = label.to_lowercase();
            assert!(
                !lower.contains("standar")
                    && !lower.contains("sistem")
                    && !lower.contains("system"),
                "{name}: {manufacturer} / {product} became brand {label}",
            );
        }
    }
}

/// 0.4.0: the YXT mouse showed 1% (a movement byte), the F108Pro receiver
/// showed Apple's logo, and the BlackShark had to stay a Razer headset.
#[test]
fn yxt_f108_blackshark_report() {
    let report = report("2026-12-04-yxt-f108-blackshark.json");
    let of = |vid: u16, pid: u16| {
        report
            .hid
            .iter()
            .filter(move |hid| hid.vendor() == vid && hid.product_id() == pid)
    };
    let brand = |vid: u16, pid: u16| {
        let hid = of(vid, pid).next().expect("device in report");
        let (manufacturer, product) = hid.strings();
        Brand::identify(vid, manufacturer, product).label()
    };

    assert!(
        of(0xB6A4, 0x4001).all(|hid| !hid.read_for_battery()),
        "YXT mouse has no battery field"
    );
    assert!(
        of(0x05AC, 0x024F).all(|hid| !hid.read_for_battery()),
        "F108Pro has no battery field"
    );

    assert_eq!(brand(0x1532, 0x0565), "Razer");
    assert_eq!(brand(0xB6A4, 0x4001), "Yxt");
    assert_eq!(brand(0x05AC, 0x024F), "Device");

    let kind = |vid: u16, pid: u16, interface: i32| {
        let hid = of(vid, pid)
            .find(|hid| hid.interface == interface)
            .expect("interface");
        let usage = Interface::hex(&hid.usage);
        DeviceKind::infer(hid.page(), usage, hid.strings().1)
    };
    assert_eq!(kind(0xB6A4, 0x4001, 0), DeviceKind::Mouse);
    assert_eq!(kind(0x05AC, 0x024F, 0), DeviceKind::Keyboard);
}
