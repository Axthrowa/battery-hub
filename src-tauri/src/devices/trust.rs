// Copyright (c) 2026 AxthrowA. All rights reserved.
//! How far a reading can be trusted, said plainly on the card: a vendor
//! protocol proven on real hardware, one built from published protocol facts
//! but not yet seen working, the standard HID battery or Windows' own value,
//! or a byte the user taught.

use serde::Serialize;

use super::reading::{RANK_DESCRIPTOR, RANK_GENERIC, RANK_TAUGHT, RANK_VENDOR};
use super::{Brand, DeviceKind, DeviceReading};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Trust {
    /// The vendor's own protocol, checked against the device itself.
    Proven,
    /// The vendor's protocol from published facts, not yet checked on hardware.
    Documented,
    /// The HID battery field or the value Windows keeps.
    #[default]
    Standard,
    /// A byte the user pointed at and confirmed by sight.
    Taught,
}

/// Hardware the vendor readers were proven on, as `(vendor, product)`.
/// Logitech mice and keyboards behind a receiver use HID++ battery features
/// shared by the whole family, proven on the PRO X2 SUPERSTRIKE.
const PROVEN_IDS: &[(u16, u16)] = &[
    (0x1532, 0x0565), // Razer BlackShark V2 HyperSpeed dongle
    (0x1532, 0x056E), // the same headset on its USB cable
    (0x3151, 0x5007), // Ajazz AJ159 Apex receiver
];

fn proven(reading: &DeviceReading) -> bool {
    if PROVEN_IDS.contains(&(reading.vendor_id, reading.product_id)) {
        return true;
    }
    // The BlackShark reader only accepts a reply that echoes the command and
    // acks it, so any headset that answered it is speaking that protocol.
    if reading.brand == Brand::razer()
        && reading.kind == DeviceKind::Headset
        && reading.model.to_ascii_lowercase().contains("blackshark")
    {
        return true;
    }
    if reading.brand == Brand::logitech() && matches!(reading.kind, DeviceKind::Mouse | DeviceKind::Keyboard) {
        return true;
    }
    reading.brand == Brand::soundcore() && reading.model.to_ascii_lowercase().contains("select 4 go")
}

pub(crate) fn of(reading: &DeviceReading) -> Trust {
    if reading.taught || reading.rank == RANK_TAUGHT {
        return Trust::Taught;
    }
    match reading.rank {
        RANK_VENDOR if proven(reading) => Trust::Proven,
        RANK_VENDOR => Trust::Documented,
        RANK_DESCRIPTOR | RANK_GENERIC => Trust::Standard,
        _ => Trust::Standard,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(brand: Brand, kind: DeviceKind, rank: u8, ids: (u16, u16)) -> DeviceReading {
        let mut reading = DeviceReading::ok(brand, "x", "2.4 GHz", 50, false);
        reading.kind = kind;
        reading.rank = rank;
        reading.vendor_id = ids.0;
        reading.product_id = ids.1;
        reading
    }

    #[test]
    fn readings_say_how_far_they_are_proven() {
        let mouse = reading(Brand::logitech(), DeviceKind::Mouse, RANK_VENDOR, (0x046D, 0xC54D));
        assert_eq!(of(&mouse), Trust::Proven);
        let headset = reading(Brand::logitech(), DeviceKind::Headset, RANK_VENDOR, (0x046D, 0x0AD8));
        assert_eq!(of(&headset), Trust::Documented, "no Logitech headset here to prove it on");
        let razer = reading(Brand::razer(), DeviceKind::Headset, RANK_VENDOR, (0x1532, 0x0565));
        assert_eq!(of(&razer), Trust::Proven);
        let mut other_dongle = reading(Brand::razer(), DeviceKind::Headset, RANK_VENDOR, (0x1532, 0x0555));
        other_dongle.model = "Razer BlackShark V2 Pro".into();
        assert_eq!(of(&other_dongle), Trust::Proven);
        let hid = reading(Brand::new("Generic"), DeviceKind::Mouse, RANK_DESCRIPTOR, (0x1234, 0x5678));
        assert_eq!(of(&hid), Trust::Standard);
        let mut taught = hid.clone();
        taught.taught = true;
        assert_eq!(of(&taught), Trust::Taught);
    }
}
