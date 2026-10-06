// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Device reports: saved to the desktop, and sent through the report relay
//! (`scripts/report-relay`) when this build knows one.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tauri::{AppHandle, Manager, State};

use crate::{devices, now_ms, Shared};

/// Write a device report to the desktop and show it in Explorer. It holds
/// what is needed to add support for a device and nothing that identifies the
/// person: IDs, HID layouts and what Battery Hub saw, without serial numbers
/// or device paths.
#[tauri::command(async)]
pub(crate) fn create_device_report(app: AppHandle, state: State<'_, Arc<Shared>>) -> Result<String, String> {
    let snapshot = state.last_snapshot.lock().unwrap().clone();
    let report = devices::report::build(snapshot.as_ref(), env!("CARGO_PKG_VERSION"));
    let text = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
    let dir = app
        .path()
        .desktop_dir()
        .or_else(|_| app.path().document_dir())
        .map_err(|e| e.to_string())?;
    let path = dir.join(format!("battery-hub-device-report-{}.json", now_ms() / 1000));
    std::fs::write(&path, text).map_err(|e| e.to_string())?;
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("explorer")
            .arg(format!("/select,{}", path.display()))
            .spawn();
    }
    Ok(path.display().to_string())
}

/// What became of a report: where its copy was saved, and whether it reached
/// the developer.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ReportOutcome {
    path: String,
    sent: bool,
    error: Option<String>,
}

/// The report relay (`scripts/report-relay`), built in from
/// `report-relay.url` or `BATTERY_HUB_REPORT_RELAY`. It holds the developer's
/// Discord webhook; this binary never does.
const REPORT_RELAY: Option<&str> = option_env!("BATTERY_HUB_REPORT_RELAY");
/// One report every few minutes at most, so a stuck button cannot flood it.
const REPORT_COOLDOWN_MS: u64 = 5 * 60 * 1000;
/// The relay refuses anything larger; saying so here saves the upload.
const REPORT_MAX_BYTES: usize = 1024 * 1024;
static LAST_REPORT_SENT_MS: AtomicU64 = AtomicU64::new(0);

/// Only an https relay is used, and never a Discord webhook itself: a build
/// configured with one would publish it to everyone who has the exe.
fn usable_relay(url: Option<&str>) -> Option<&str> {
    url.map(str::trim).filter(|url| {
        let lower = url.to_ascii_lowercase();
        lower.starts_with("https://") && !lower.contains("/api/webhooks/")
    })
}

fn report_relay() -> Option<&'static str> {
    usable_relay(REPORT_RELAY)
}

/// Whether reports can be sent to the developer from this build.
#[tauri::command]
pub(crate) fn device_report_can_send() -> bool {
    report_relay().is_some()
}

/// What the relay's answer means to the person who pressed the button.
fn relay_error(status: u16) -> String {
    match status {
        413 => "The report is larger than the relay accepts.".into(),
        429 => "Too many reports were sent just now; try again in a few minutes.".into(),
        400..=499 => format!("The relay refused the report ({status})."),
        _ => format!("The relay is unavailable ({status})."),
    }
}

/// Save the device report to the desktop and send it to the developer through
/// the report relay. The report holds device names, USB ids and HID layouts —
/// no serial numbers, device paths or personal data.
#[tauri::command]
pub(crate) async fn send_device_report(app: AppHandle, state: State<'_, Arc<Shared>>) -> Result<ReportOutcome, String> {
    let snapshot = state.last_snapshot.lock().unwrap().clone();
    let report = devices::report::build(snapshot.as_ref(), env!("CARGO_PKG_VERSION"));
    let text = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
    let dir = app
        .path()
        .desktop_dir()
        .or_else(|_| app.path().document_dir())
        .map_err(|e| e.to_string())?;
    let path = dir.join(format!("battery-hub-device-report-{}.json", now_ms() / 1000));
    std::fs::write(&path, &text).map_err(|e| e.to_string())?;
    let path_text = path.display().to_string();
    let Some(relay) = report_relay() else {
        return Ok(ReportOutcome { path: path_text, sent: false, error: None });
    };
    let now = now_ms();
    let last = LAST_REPORT_SENT_MS.load(Ordering::Relaxed);
    if last != 0 && now.saturating_sub(last) < REPORT_COOLDOWN_MS {
        return Ok(ReportOutcome {
            path: path_text,
            sent: false,
            error: Some("A report was just sent; try again in a few minutes.".into()),
        });
    }
    let body = serde_json::to_vec(&report).map_err(|e| e.to_string())?;
    if body.len() > REPORT_MAX_BYTES {
        return Ok(ReportOutcome {
            path: path_text,
            sent: false,
            error: Some(relay_error(413)),
        });
    }
    let sent = tauri::async_runtime::spawn_blocking(move || -> Result<(), String> {
        let version = env!("CARGO_PKG_VERSION");
        let response = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(20))
            .user_agent(format!("BatteryHub/{version}"))
            .build()
            .map_err(|e| e.to_string())?
            .post(relay)
            .header("content-type", "application/json")
            .header("x-battery-hub-version", version)
            .body(body)
            .send()
            .map_err(|e| e.to_string())?;
        if response.status().is_success() {
            Ok(())
        } else {
            Err(relay_error(response.status().as_u16()))
        }
    })
    .await
    .map_err(|e| e.to_string())?;
    match sent {
        Ok(()) => {
            LAST_REPORT_SENT_MS.store(now, Ordering::Relaxed);
            Ok(ReportOutcome { path: path_text, sent: true, error: None })
        }
        Err(error) => Ok(ReportOutcome { path: path_text, sent: false, error: Some(error) }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_go_to_an_https_relay_and_never_to_a_webhook() {
        assert_eq!(
            usable_relay(Some(" https://relay.example.workers.dev/report ")),
            Some("https://relay.example.workers.dev/report")
        );
        assert_eq!(usable_relay(Some("http://relay.example/report")), None);
        assert_eq!(usable_relay(Some("https://discord.com/api/webhooks/1/x")), None);
        assert_eq!(usable_relay(Some("https://DISCORDAPP.com/API/WEBHOOKS/1/x")), None);
        assert_eq!(usable_relay(None), None);
        // Whatever this build was given, it is not a webhook.
        assert!(REPORT_RELAY.is_none_or(|url| !url.to_ascii_lowercase().contains("/api/webhooks/")));
    }

    #[test]
    fn relay_refusals_read_as_reasons() {
        assert!(relay_error(429).contains("try again"));
        assert!(relay_error(413).contains("larger"));
        assert!(relay_error(400).contains("400"));
        assert!(relay_error(502).contains("unavailable"));
    }
}
