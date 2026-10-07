// Copyright (c) 2026 AxthrowA. All rights reserved.
fn main() {
    // Where "Send report" posts: the report relay (scripts/report-relay), from
    // `BATTERY_HUB_REPORT_RELAY` or the git-ignored `report-relay.url`. The
    // relay holds the Discord webhook; the binary never does, because anything
    // compiled in can be read back out of the exe. Without a relay the report
    // is only saved to the desktop.
    println!("cargo:rerun-if-changed=report-relay.url");
    println!("cargo:rerun-if-env-changed=BATTERY_HUB_REPORT_RELAY");
    let relay = std::env::var("BATTERY_HUB_REPORT_RELAY")
        .ok()
        .or_else(|| std::fs::read_to_string("report-relay.url").ok());
    if let Some(url) = relay {
        let url = url.trim();
        let lower = url.to_ascii_lowercase();
        if lower.contains("/api/webhooks/") {
            println!(
                "cargo:warning=report relay ignored: that is a Discord webhook, which must stay in the relay's secrets"
            );
        } else if lower.starts_with("https://") && !url.chars().any(char::is_whitespace) {
            println!("cargo:rustc-env=BATTERY_HUB_REPORT_RELAY={url}");
        } else if !url.is_empty() {
            println!("cargo:warning=report relay ignored: it must be an https:// URL");
        }
    }
    tauri_build::build()
}
