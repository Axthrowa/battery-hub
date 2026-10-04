// Copyright (c) 2026 AxthrowA. All rights reserved.
fn main() {
    // Where "Send report" posts: a Discord webhook URL kept out of the
    // repository in `report-webhook.url` (git-ignored). Without it the
    // report is only saved to the desktop.
    println!("cargo:rerun-if-changed=report-webhook.url");
    if let Ok(url) = std::fs::read_to_string("report-webhook.url") {
        let url = url.trim();
        if url.starts_with("https://discord.com/api/webhooks/") || url.starts_with("https://discordapp.com/api/webhooks/") {
            println!("cargo:rustc-env=BATTERY_HUB_REPORT_WEBHOOK={url}");
        }
    }
    tauri_build::build()
}
