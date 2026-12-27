// Copyright (c) 2026 AxthrowA. All rights reserved.
//! CSV export of the battery history and the charge statistics.
//!
//! Two files land on the desktop: every stored reading, and per device its
//! current charge and each measured cycle. Plain RFC 4180 CSV (comma, dot
//! decimals), UTF-8 with a byte-order mark so Excel reads the device names
//! right. A device name is hardware- or user-supplied text, so any field that
//! a spreadsheet would run as a formula is defused with a leading apostrophe.

use std::collections::HashMap;
use std::sync::Arc;

use chrono::{Local, SecondsFormat, TimeZone};
use tauri::{AppHandle, Manager, State};

use crate::history::health;
use crate::public_id::{mask_addresses, public_key_of};
use crate::samples::Sample;
use crate::{now_ms, LockExt, Shared};

fn field(value: &str) -> String {
    let defused = if value.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        format!("'{value}")
    } else {
        value.to_string()
    };
    if defused.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", defused.replace('"', "\"\""))
    } else {
        defused
    }
}

fn row(fields: &[String]) -> String {
    let mut line = fields.iter().map(|f| field(f)).collect::<Vec<_>>().join(",");
    line.push_str("\r\n");
    line
}

fn time(ms: u64) -> String {
    Local
        .timestamp_millis_opt(ms as i64)
        .single()
        .map(|at| at.to_rfc3339_opts(SecondsFormat::Secs, false))
        .unwrap_or_default()
}

fn hours(ms: Option<u64>) -> String {
    ms.map(|ms| format!("{:.2}", ms as f64 / 3_600_000.0)).unwrap_or_default()
}

fn opt<T: ToString>(value: Option<T>) -> String {
    value.map(|v| v.to_string()).unwrap_or_default()
}

pub(crate) fn history_csv(
    samples: &HashMap<String, Vec<Sample>>,
    names: &HashMap<String, String>,
    only: Option<&str>,
) -> String {
    let mut out = String::from("\u{feff}");
    out += &row(&["device", "key", "time", "percent", "charging"].map(String::from));
    let mut keys: Vec<&String> = samples.keys().filter(|k| only.is_none_or(|o| o == k.as_str())).collect();
    keys.sort();
    for key in keys {
        let public = public_key_of(key);
        let name = names.get(key).map_or_else(|| public.clone(), |name| mask_addresses(name));
        for sample in &samples[key] {
            out += &row(&[
                name.clone(),
                public.clone(),
                time(sample.0 * 1000),
                sample.1.to_string(),
                (sample.2 != 0).to_string(),
            ]);
        }
    }
    out
}

pub(crate) fn charges_csv(
    history: &HashMap<String, crate::history::ChargeHistoryEntry>,
    names: &HashMap<String, String>,
    only: Option<&str>,
) -> String {
    let mut out = String::from("\u{feff}");
    out += &row(&[
        "device",
        "key",
        "record",
        "time",
        "in_use_hours",
        "used_percent",
        "elapsed_hours",
        "hours_per_full_estimate",
        "capacity_estimate_percent",
    ]
    .map(String::from));
    let mut keys: Vec<&String> = history.keys().filter(|k| only.is_none_or(|o| o == k.as_str())).collect();
    keys.sort();
    for key in keys {
        let entry = &history[key];
        let public = public_key_of(key);
        let name = names.get(key).map_or_else(|| public.clone(), |name| mask_addresses(name));
        let found = health(&entry.cycles);
        let current = entry.current();
        if current.full_at_ms.is_some() {
            out += &row(&[
                name.clone(),
                public.clone(),
                "current".into(),
                opt(current.full_at_ms.map(time)),
                hours(current.active_ms),
                opt(current.consumed),
                hours(current.runtime_ms),
                opt(found.map(|h| format!("{:.1}", h.hours_per_full))),
                opt(found.and_then(|h| h.capacity_percent)),
            ]);
        }
        for cycle in &entry.cycles {
            out += &row(&[
                name.clone(),
                public.clone(),
                "cycle".into(),
                time(cycle.ended_ms),
                hours(Some(cycle.active_ms)),
                cycle.consumed.to_string(),
                String::new(),
                format!("{:.1}", cycle.hours_per_full()),
                String::new(),
            ]);
        }
    }
    out
}

/// Write both files to the desktop (or Documents) and show them in Explorer.
/// `key` limits the export to one device.
#[tauri::command(async)]
pub(crate) fn export_csv(app: AppHandle, state: State<'_, Arc<Shared>>, key: Option<String>) -> Result<Vec<String>, String> {
    let names: HashMap<String, String> = state
        .last_snapshot
        .locked()
        .as_ref()
        .map(|snapshot| {
            snapshot
                .devices
                .iter()
                .filter_map(|d| Some((d.history_key.clone()?, d.display_name())))
                .collect()
        })
        .unwrap_or_default();
    let only = key.as_deref();
    let history_text = history_csv(state.samples.locked().all(), &names, only);
    let charges_text = charges_csv(&state.charge_history.locked(), &names, only);
    let history_path = to_desktop(&app, "battery-hub-history", "csv", &history_text)?;
    let charges_path = to_desktop(&app, "battery-hub-charges", "csv", &charges_text)?;
    show_in_explorer(&history_path);
    Ok(vec![history_path, charges_path])
}

/// Write `<name>-<seconds>.<ending>` to the desktop, or to Documents without
/// one, and return its path.
pub(crate) fn to_desktop(app: &AppHandle, name: &str, ending: &str, text: &str) -> Result<String, String> {
    let dir = app
        .path()
        .desktop_dir()
        .or_else(|_| app.path().document_dir())
        .map_err(|e| e.to_string())?;
    let path = dir.join(format!("{name}-{}.{ending}", now_ms() / 1000));
    crate::store::write_whole(&path, text.as_bytes()).map_err(|e| e.to_string())?;
    Ok(path.display().to_string())
}

pub(crate) fn show_in_explorer(path: &str) {
    #[cfg(windows)]
    let _ = crate::trust::explorer().arg(format!("/select,{path}")).spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_are_quoted_and_formulas_defused() {
        assert_eq!(field("PRO X2"), "PRO X2");
        assert_eq!(field("a,b"), "\"a,b\"");
        assert_eq!(field("say \"hi\""), "\"say \"\"hi\"\"\"");
        assert_eq!(field("=HYPERLINK(\"x\")"), "\"'=HYPERLINK(\"\"x\"\")\"");
        assert_eq!(field("+1"), "'+1");
        assert_eq!(field("-5"), "'-5");
    }

    #[test]
    fn the_history_file_lists_every_reading_of_the_chosen_devices() {
        let mut samples = HashMap::new();
        samples.insert("model:a:mouse".to_string(), vec![Sample(1, 80, 0), Sample(901, 79, 1)]);
        samples.insert("model:b:keys".to_string(), vec![Sample(1, 50, 0)]);
        let names = HashMap::from([("model:a:mouse".to_string(), "Mouse, Pro".to_string())]);
        let all = history_csv(&samples, &names, None);
        assert!(all.starts_with("\u{feff}device,key,time,percent,charging\r\n"));
        assert_eq!(all.lines().count(), 4);
        assert!(all.contains("\"Mouse, Pro\",model:a:mouse,"));
        assert!(all.contains(",79,true\r\n"));
        assert!(all.contains("model:b:keys,model:b:keys,"), "a device without a name uses its key");
        let one = history_csv(&samples, &names, Some("model:b:keys"));
        assert_eq!(one.lines().count(), 2);
    }

    #[test]
    fn the_key_column_holds_the_public_id() {
        let key = "id:bluetooth:001122334455:Mouse";
        let samples = HashMap::from([(key.to_string(), vec![Sample(1, 80, 0)])]);
        let text = history_csv(&samples, &HashMap::new(), Some(key));
        assert!(!crate::public_id::tests::has_address(&text), "{text}");
        assert!(text.contains(&format!(",{},", public_key_of(key))), "{text}");
        let names = HashMap::from([(key.to_string(), "Bluetooth 00:11:22:33:44:55".to_string())]);
        let cycle = crate::history::CycleRecord { ended_ms: 5, active_ms: 5, consumed: 80 };
        let mut entry = crate::history::ChargeHistoryEntry::default();
        entry.cycles.push(cycle);
        let charges = HashMap::from([(key.to_string(), entry)]);
        for text in [history_csv(&samples, &names, None), charges_csv(&charges, &names, None)] {
            assert_eq!(text.lines().count(), 2, "{text}");
            assert!(!crate::public_id::tests::squeezed(&text).contains("001122334455"), "{text}");
        }
    }
}
