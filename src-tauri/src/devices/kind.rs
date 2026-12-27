// Copyright (c) 2026 AxthrowA. All rights reserved.
//! What a device is, when nobody has given it artwork.
//!
//! A receiver reports a generic product string and a brand the app may have no
//! logo for, which leaves every such device wearing the same placeholder. The
//! shape of the thing is knowable though: the readers that speak a vendor
//! protocol know what they are talking to, HID says so outright for anything
//! plugged in directly, and the rest is legible in the name.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DeviceKind {
    Keyboard,
    Mouse,
    Headset,
    Speaker,
    Gamepad,
    Device,
}

impl DeviceKind {
    /// HID says what a directly attached device is. A 2.4 GHz receiver publishes
    /// a collection per peripheral it can pair with, so this only settles the
    /// question for devices that speak for themselves.
    pub fn from_usage(usage_page: u16, usage: u16) -> Option<Self> {
        match (usage_page, usage) {
            (0x01, 0x06) => Some(Self::Keyboard),
            (0x01, 0x02) => Some(Self::Mouse),
            (0x01, 0x04 | 0x05) => Some(Self::Gamepad),
            (0x0B, _) => Some(Self::Headset),
            _ => None,
        }
    }

    /// Last resort: product-name hints. Keep model fragments specific enough
    /// that one product family does not assign the wrong device type to another.
    pub fn from_name(name: &str) -> Self {
        let hay = name.to_ascii_lowercase();
        const GAMEPAD: &[&str] = &[
            "controller",
            "gamepad",
            "joystick",
            "xbox",
            "dualsense",
            "dualshock",
            "wireless controller",
            "pro controller",
            "joy-con",
            "8bitdo",
            "gamesir",
            "flydigi",
        ];
        const HEADSET: &[&str] = &[
            "headset",
            "headphone",
            "earphone",
            "earbud",
            "buds",
            "airpods",
            "kulaklik",
            "blackshark",
            "kraken",
            "barracuda",
            "nari",
            "liberty",
            "life q",
            "wh-",
            "wf-",
            "arctis",
            "nova",
            "hs70",
            "hs80",
            "virtuoso",
            "void",
            "cloud",
        ];
        const SPEAKER: &[&str] = &["speaker", "select 4 go", "soundcore boom", "jbl flip"];
        const KEYBOARD: &[&str] = &[
            "keyboard",
            "klavye",
            "keeb",
            "keychron",
            "keydous",
            "blackwidow",
            "huntsman",
            "deathstalker",
            "steelseries apex",
            "g915",
            "g815",
            "f75",
            "f87",
            "f99",
            "gmk",
        ];
        const MOUSE: &[&str] = &[
            "mouse",
            "mice",
            "fare",
            "superlight",
            "superstrike",
            "deathadder",
            "viper",
            "basilisk",
            "naga",
            "cobra",
            "aerox",
            "rival",
            "prime",
            "aj159",
            "aj199",
            "aj139",
            "dragonfly",
            "vxe",
            "vgn",
            "darmoshark",
            "lamzu",
            "pulsar",
            "zaopin",
        ];
        // Windows files some speakers under headsets, so a speaker comes first.
        if SPEAKER.iter().any(|hint| hay.contains(hint)) {
            return Self::Speaker;
        }
        // A name that says what the thing is beats the makers and models below:
        // Xbox headsets, Keychron mice.
        for (word, kind) in [
            ("headset", Self::Headset),
            ("headphone", Self::Headset),
            ("keyboard", Self::Keyboard),
            ("mouse", Self::Mouse),
        ] {
            if hay.contains(word) {
                return kind;
            }
        }
        if GAMEPAD.iter().any(|hint| hay.contains(hint)) {
            return Self::Gamepad;
        }
        if HEADSET.iter().any(|hint| hay.contains(hint)) {
            return Self::Headset;
        }
        if KEYBOARD.iter().any(|hint| hay.contains(hint)) {
            return Self::Keyboard;
        }
        if MOUSE.iter().any(|hint| hay.contains(hint)) {
            return Self::Mouse;
        }
        Self::Device
    }

    /// What HID knows, falling back to what the name suggests.
    pub fn infer(usage_page: u16, usage: u16, name: &str) -> Self {
        Self::from_usage(usage_page, usage).unwrap_or_else(|| Self::from_name(name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_that_says_what_it_is_beats_its_brand() {
        for (name, kind) in [
            ("Xbox Wireless Headset", DeviceKind::Headset),
            ("Keychron M3 Mouse", DeviceKind::Mouse),
            ("8BitDo Retro Mechanical Keyboard", DeviceKind::Keyboard),
            ("Corsair Void Mouse", DeviceKind::Mouse),
        ] {
            assert_eq!(DeviceKind::from_name(name), kind, "{name}");
        }
    }

    #[test]
    fn a_name_without_such_a_word_goes_by_its_brand_or_model() {
        for (name, kind) in [
            ("Xbox Wireless Controller", DeviceKind::Gamepad),
            ("SteelSeries Arctis Nova 7", DeviceKind::Headset),
            ("Keychron K8 Pro", DeviceKind::Keyboard),
            ("SteelSeries Aerox 3 Wireless", DeviceKind::Mouse),
            ("Some Dongle", DeviceKind::Device),
        ] {
            assert_eq!(DeviceKind::from_name(name), kind, "{name}");
        }
    }

    #[test]
    fn a_speaker_that_windows_files_under_headsets_stays_a_speaker() {
        assert_eq!(DeviceKind::from_name("Communication.Headset.Bluetooth soundcore Select 4 Go"), DeviceKind::Speaker);
    }
}
