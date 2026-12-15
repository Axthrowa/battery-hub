// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Firmware updates go through the vendor's own app: Battery Hub never writes
//! firmware. G HUB reports and starts updates through its local API
//! (`devices::ghub`); for the other brands the vendor app is opened.

use std::path::PathBuf;

use serde::Serialize;

use crate::devices::ghub;

/// Each brand's app, under `%ProgramFiles%`, and the name shown for it.
const VENDOR_APPS: [(&str, &str, &str); 4] = [
    ("logitech", r"LGHUB\lghub.exe", "Logitech G HUB"),
    ("razer", r"Razer\RazerAppEngine\RazerAppEngine.exe", "Razer Synapse"),
    ("steelseries", r"SteelSeries\GG\SteelSeriesGGClient.exe", "SteelSeries GG"),
    ("corsair", r"Corsair\Corsair iCUE5 Software\iCUE.exe", "Corsair iCUE"),
];

/// The installed app for this brand: its path and name.
fn vendor_app(brand: &str) -> Option<(PathBuf, &'static str)> {
    let brand = brand.to_ascii_lowercase();
    let root = std::env::var_os("ProgramFiles").map(PathBuf::from)?;
    VENDOR_APPS
        .iter()
        .find(|(key, _, _)| brand.contains(key))
        .map(|(_, exe, name)| (root.join(exe), *name))
        .filter(|(path, _)| path.is_file())
}

/// Whether this brand's app is installed; looked up once per run.
pub(crate) fn has_vendor_app(brand: &str) -> bool {
    static INSTALLED: std::sync::OnceLock<Vec<&'static str>> = std::sync::OnceLock::new();
    let brand = brand.to_ascii_lowercase();
    INSTALLED
        .get_or_init(|| VENDOR_APPS.iter().map(|(key, _, _)| *key).filter(|key| vendor_app(key).is_some()).collect())
        .iter()
        .any(|key| brand.contains(key))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FirmwareInfo {
    /// The vendor app installed for this brand, if any.
    pub vendor_app: Option<&'static str>,
    /// G HUB's view, for Logitech devices while G HUB runs.
    pub ghub: Option<ghub::Firmware>,
}

#[tauri::command(async)]
pub fn firmware_status(brand: String, product_id: u16, name: String, check: bool) -> FirmwareInfo {
    let app = vendor_app(&brand);
    let ghub = (brand.eq_ignore_ascii_case("logitech") && app.is_some())
        .then(|| ghub::firmware(product_id, &name, check))
        .flatten();
    FirmwareInfo { vendor_app: app.map(|(_, name)| name), ghub }
}

#[tauri::command(async)]
pub fn start_firmware_update(product_id: u16, name: String) -> Result<(), String> {
    ghub::start_update(product_id, &name)
}

#[tauri::command(async)]
pub fn open_vendor_app(brand: String) -> Result<(), String> {
    let (path, _) = vendor_app(&brand).ok_or("no vendor app installed")?;
    std::process::Command::new(path).spawn().map(|_| ()).map_err(|err| err.to_string())
}

#[cfg(test)]
mod tests {
    use super::VENDOR_APPS;

    #[test]
    fn every_brand_has_one_app() {
        for (key, _, _) in VENDOR_APPS {
            assert_eq!(VENDOR_APPS.iter().filter(|(other, _, _)| key.contains(other)).count(), 1, "{key}");
        }
    }
}
