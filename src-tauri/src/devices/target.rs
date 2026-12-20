// Copyright (c) 2026 AxthrowA. All rights reserved.
//! What a reader is about to write to, as plain values.
//!
//! Every built-in reader and settings writer that sends a vendor frame decides
//! from a `Target` alone, so the decision can be pinned by a table instead of
//! by hardware. Catalogue rules (`rules.rs`) have a matcher of their own.

use hidapi::DeviceInfo;

pub(crate) struct Target<'a> {
    pub vendor_id: u16,
    pub product_id: u16,
    pub interface: i32,
    pub usage_page: u16,
    pub usage: u16,
    pub product: &'a str,
}

impl<'a> From<&'a DeviceInfo> for Target<'a> {
    fn from(info: &'a DeviceInfo) -> Self {
        Target {
            vendor_id: info.vendor_id(),
            product_id: info.product_id(),
            interface: info.interface_number(),
            usage_page: info.usage_page(),
            usage: info.usage(),
            product: info.product_string().unwrap_or(""),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::{aula, ajazz, corsair, headsets, hyperx, logitech, logitech_headset, razer, steelseries};

    /// Every reader that would send a frame to this device.
    fn readers(t: &Target, experimental: bool) -> Vec<&'static str> {
        let mut out = Vec::new();
        if ajazz::writes_to(t) {
            out.push("ajazz");
        }
        if aula::writes_to(t) {
            out.push("aula");
        }
        if logitech::writes_to(t) {
            out.push("logitech");
        }
        if t.vendor_id == crate::devices::hid::RAZER_VID {
            if razer::is_headset(t) {
                out.push("razer-headset");
            } else if razer::openrazer_target_id(t, experimental).is_some() {
                out.push("openrazer");
            }
        }
        let lists: [(&str, &[crate::devices::known::Model]); 5] = [
            ("corsair", corsair::MODELS),
            ("headsets", headsets::MODELS),
            ("hyperx", hyperx::MODELS),
            ("logitech_headset", logitech_headset::MODELS),
            ("steelseries", steelseries::MODELS),
        ];
        for (name, models) in lists {
            if models.iter().any(|m| crate::devices::known::matches(m, t)) {
                out.push(name);
            }
        }
        out
    }

    #[test]
    fn only_the_matching_reader_writes_to_a_device() {
        let t = |vid, pid, interface, page, usage, product| Target { vendor_id: vid, product_id: pid, interface, usage_page: page, usage, product };
        let cases: &[(Target, &[&str])] = &[
            (t(0x3151, 0x5007, 2, 0xFFFF, 2, "AJAZZ 2.4G 8K"), &["ajazz"]),
            (t(0x3151, 0x5007, 0, 0x0001, 2, "AJAZZ 2.4G 8K"), &[]),
            // The mouse on its cable uses the same control collection as the receivers.
            (t(0x3151, 0x4026, 2, 0xFFFF, 2, "AJ159 APEX"), &["ajazz"]),
            // OEM vendor ids shared by unrelated keyboards and mice.
            // Aula reads 1A2C too, on its own pages; report 0x13 is refused by Windows elsewhere.
            (t(0x1A2C, 0x0042, 1, 0xFF00, 1, "USB Keyboard"), &["aula"]),
            (t(0x1A2C, 0x0042, 1, 0xFFFF, 2, "USB Keyboard"), &[]),
            (t(0x093A, 0x2510, 0, 0xFF00, 1, "USB Optical Mouse"), &[]),
            (t(0x18F8, 0x0F97, 1, 0xFFFF, 2, "Gaming Mouse"), &[]),
            // An Ajazz-branded keyboard on a Compx receiver: F7 frames silence it.
            (t(0x3554, 0xFA09, 1, 0xFFFF, 2, "AJAZZ AK820"), &[]),
            (t(0x1532, 0x0565, 3, 0xFF14, 1, "Razer BlackShark V2 HS"), &["razer-headset"]),
            (t(0x1532, 0x007D, 0, 0x0001, 2, "Razer DeathAdder V2 Pro"), &["openrazer"]),
            (t(0x1532, 0x0F1F, 0, 0x0001, 2, "Razer Chroma ARGB"), &[]),
            (t(0x046D, 0xC54D, 2, 0xFF00, 2, "USB Receiver"), &["logitech"]),
            (t(0x046D, 0xAAAA, 0, 0xFF00, 2, "Unifying bootloader"), &[]),
            (t(0x046D, 0xAB07, 0, 0xFF00, 2, "Bolt bootloader"), &[]),
            (t(0x054C, 0x0CE6, 3, 0x0001, 5, "DualSense"), &[]),
        ];
        for (target, expected) in cases {
            assert_eq!(readers(target, false), *expected, "{}", target.product);
        }
        // The experimental switch widens OpenRazer to unlisted mice, never to a headset.
        let razer = |pid, product| Target { vendor_id: 0x1532, product_id: pid, interface: 0, usage_page: 0x0001, usage: 2, product };
        assert_eq!(readers(&razer(0x0565, "Razer BlackShark V2 HS"), true), ["razer-headset"]);
        assert_eq!(readers(&razer(0x0F1F, "Razer Chroma ARGB"), true), ["openrazer"]);
    }
}
