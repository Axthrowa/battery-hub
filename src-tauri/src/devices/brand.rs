// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Brand identity — known vendors + automatic classification from product names.

use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(transparent)]
pub struct Brand(String);

impl Brand {
    pub fn new(id: impl Into<String>) -> Self {
        let raw = id.into();
        let slug = slugify(&raw);
        Self(if slug.is_empty() {
            "device".into()
        } else {
            slug
        })
    }

    pub fn label(&self) -> String {
        match self.0.as_str() {
            "razer" => "Razer".into(),
            "logitech" => "Logitech".into(),
            "ajazz" => "Ajazz".into(),
            "aula" => "Aula".into(),
            "soundcore" | "anker" => "Soundcore".into(),
            "steelseries" => "SteelSeries".into(),
            "corsair" => "Corsair".into(),
            "hyperx" => "HyperX".into(),
            "sony" => "Sony".into(),
            "playstation" => "PlayStation".into(),
            "xbox" => "Xbox".into(),
            "microsoft" => "Microsoft".into(),
            "nintendo" => "Nintendo".into(),
            "8bitdo" => "8BitDo".into(),
            "gamesir" => "GameSir".into(),
            "flydigi" => "Flydigi".into(),
            "apple" => "Apple".into(),
            "samsung" => "Samsung".into(),
            "jbl" => "JBL".into(),
            "bose" => "Bose".into(),
            "xiaomi" | "redmi" => "Xiaomi".into(),
            "huawei" => "Huawei".into(),
            "hp" => "HP".into(),
            "dell" => "Dell".into(),
            "lenovo" => "Lenovo".into(),
            "asus" | "rog" => "ASUS".into(),
            "keychron" => "Keychron".into(),
            "glorious" => "Glorious".into(),
            "pulsar" => "Pulsar".into(),
            "varmilo" => "Varmilo".into(),
            "bytech" | "by-tech" => "BY Tech".into(),
            "attackshark" => "Attack Shark".into(),
            "vgn" => "VGN".into(),
            "vxe" => "VXE".into(),
            "lamzu" => "Lamzu".into(),
            "darmoshark" => "Darmoshark".into(),
            "machenike" => "Machenike".into(),
            "fantech" => "Fantech".into(),
            "nuphy" => "NuPhy".into(),
            "epomaker" => "EPOMAKER".into(),
            "royalkludge" => "Royal Kludge".into(),
            "akko" => "Akko".into(),
            "monsgeek" => "MonsGeek".into(),
            "wooting" => "Wooting".into(),
            "ducky" => "Ducky".into(),
            "endgamegear" => "Endgame Gear".into(),
            "finalmouse" => "Finalmouse".into(),
            "roccat" => "Roccat".into(),
            "mchose" => "MCHOSE".into(),
            "turtlebeach" => "Turtle Beach".into(),
            "sennheiser" => "Sennheiser".into(),
            "beats" => "Beats".into(),
            "generic" | "device" => "Device".into(),
            other => title_case(other),
        }
    }

    pub fn razer() -> Self {
        Self::new("razer")
    }
    pub fn logitech() -> Self {
        Self::new("logitech")
    }
    pub fn ajazz() -> Self {
        Self::new("ajazz")
    }
    pub fn soundcore() -> Self {
        Self::new("soundcore")
    }
    pub fn generic() -> Self {
        Self::new("generic")
    }

    /// USB vendor IDs, which say who built the hardware even when the strings
    /// do not. A 2.4 GHz receiver almost always names itself after the radio
    /// ("2.4G Wireless Receiver", "USB Gaming Mouse") and leaves the
    /// manufacturer field to the chipset house, so guessing a brand from those
    /// strings is how a keyboard ends up filed under "Cx" or "4G".
    const VENDOR_IDS: &[(u16, &str)] = &[
        (0x1532, "razer"),
        (0x046D, "logitech"),
        (0x3151, "ajazz"),
        (0x3554, "aula"),
        (0x258A, "bytech"),
        (0x372E, "aula"),
        (0x1038, "steelseries"),
        (0x1B1C, "corsair"),
        (0x0951, "hyperx"),
        (0x03F0, "hp"),
        (0x045E, "microsoft"),
        (0x05AC, "apple"),
        (0x054C, "sony"),
        (0x057E, "nintendo"),
        (0x2DC8, "8bitdo"),
        (0x2017, "gamesir"),
        (0x0B05, "asus"),
        (0x28DA, "glorious"),
        (0x3367, "keychron"),
        (0x3434, "keychron"),
        (0x320F, "akko"),
        (0x24AE, "redragon"),
        (0x24F0, "redragon"),
        (0x2717, "xiaomi"),
        (0x25A7, "rapoo"),
        (0x2EA8, "pulsar"),
        (0x291A, "anker"),
        (0x3696, "attackshark"),
        (0x342D, "lamzu"),
        (0x1E7D, "roccat"),
        (0x10F5, "turtlebeach"),
        (0x3142, "wooting"),
        (0x2FE9, "fantech"),
        (0x2B4B, "nuphy"),
    ];

    /// Who built the hardware, from the USB vendor ID alone.
    pub fn from_vendor_id(vendor_id: u16) -> Option<Self> {
        Self::VENDOR_IDS
            .iter()
            .find(|(id, _)| *id == vendor_id)
            .map(|(_, slug)| Self::new(*slug))
    }

    /// Vendor IDs that cheap peripherals borrow. An "F108Pro Dongle" keyboard
    /// receiver enumerates as Apple's 05AC; Apple's own hardware always says
    /// Apple or names an Apple product, so the ID only counts when it does.
    const BORROWED_VIDS: &[u16] = &[0x05AC];

    /// The vendor ID when it is known, the strings otherwise. Prefer this over
    /// `classify` wherever a vendor ID is in reach.
    pub fn identify(vendor_id: u16, manufacturer: &str, product: &str) -> Self {
        let named = || Self::classify(manufacturer, product);
        match Self::from_vendor_id(vendor_id) {
            Some(vendor) if Self::BORROWED_VIDS.contains(&vendor_id) => {
                let named = named();
                if named == vendor {
                    vendor
                } else {
                    named
                }
            }
            Some(vendor) => vendor,
            None => named(),
        }
    }

    /// Words in a device's strings that name its brand.
    const NAME_RULES: &[(&str, &str)] = &[
        ("razer", "razer"),
        ("logitech", "logitech"),
        ("logi ", "logitech"),
        ("ajazz", "ajazz"),
        ("soundcore", "soundcore"),
        ("anker", "soundcore"),
        ("steelseries", "steelseries"),
        ("corsair", "corsair"),
        ("hyperx", "hyperx"),
        ("kingston", "hyperx"),
        ("dualsense", "playstation"),
        ("dualshock", "playstation"),
        ("playstation", "playstation"),
        ("sony", "sony"),
        ("xbox", "xbox"),
        ("microsoft", "microsoft"),
        ("surface ", "microsoft"),
        ("nintendo", "nintendo"),
        ("joy-con", "nintendo"),
        ("8bitdo", "8bitdo"),
        ("gamesir", "gamesir"),
        ("flydigi", "flydigi"),
        ("apple", "apple"),
        ("magic keyboard", "apple"),
        ("magic mouse", "apple"),
        ("magic trackpad", "apple"),
        ("airpods", "apple"),
        ("samsung", "samsung"),
        ("jbl", "jbl"),
        ("harman", "jbl"),
        ("bose", "bose"),
        ("xiaomi", "xiaomi"),
        ("redmi", "xiaomi"),
        ("huawei", "huawei"),
        ("keychron", "keychron"),
        ("aula", "aula"),
        ("redragon", "redragon"),
        ("rapoo", "rapoo"),
        ("akko", "akko"),
        ("glorious", "glorious"),
        ("pulsar", "pulsar"),
        ("varmilo", "varmilo"),
        ("by tech", "bytech"),
        ("bytech", "bytech"),
        ("attack shark", "attackshark"),
        ("attackshark", "attackshark"),
        ("dragonfly", "vgn"),
        ("vgn", "vgn"),
        ("vxe", "vxe"),
        ("lamzu", "lamzu"),
        ("darmoshark", "darmoshark"),
        ("machenike", "machenike"),
        ("fantech", "fantech"),
        ("nuphy", "nuphy"),
        ("epomaker", "epomaker"),
        ("royal kludge", "royalkludge"),
        ("rk keyboard", "royalkludge"),
        ("monsgeek", "monsgeek"),
        ("wooting", "wooting"),
        ("ducky", "ducky"),
        ("endgame gear", "endgamegear"),
        ("finalmouse", "finalmouse"),
        ("roccat", "roccat"),
        ("turtle beach", "turtlebeach"),
        ("sennheiser", "sennheiser"),
        ("beats", "beats"),
        ("asus", "asus"),
        ("rog ", "asus"),
        ("lenovo", "lenovo"),
        ("dell", "dell"),
        ("hewlett", "hp"),
        (" hp ", "hp"),
    ];

    /// Whether this is a brand from the lists here, rather than a word taken
    /// from the device's own strings.
    pub fn is_known(&self) -> bool {
        let named = Self::NAME_RULES.iter().map(|(_, id)| *id);
        named.chain(Self::VENDOR_IDS.iter().map(|(_, id)| *id)).any(|id| id == self.0)
    }

    /// Infer brand from manufacturer / product strings (any vendor).
    pub fn classify(manufacturer: &str, product: &str) -> Self {
        let hay = format!(" {manufacturer} {product} ").to_ascii_lowercase();
        for (needle, id) in Self::NAME_RULES {
            if hay.contains(needle) {
                return Self::new(*id);
            }
        }
        // The manufacturer property is the best available label for an
        // unlisted vendor.  A product may start with a model code (GMK87,
        // EC2-CW), which is not a brand.  Skip generic Windows/OEM strings
        // before using the reported manufacturer as an unknown brand.
        if let Some(manufacturer) = credible_manufacturer(manufacturer) {
            return Self::new(manufacturer);
        }
        // Fall back to the first token that could actually be a brand. A
        // generic OEM string like "2.4G Wireless Receiver" has none, and
        // inventing one from it produced brands such as "4g".
        // A word with letters outside a-z describes the device in its user's
        // language ("Kulaklık").
        Self::leading_word(product, char::is_alphanumeric)
            .filter(|word| word.is_ascii())
            .map_or_else(Self::generic, Self::new)
    }

    /// Only the leading word can plausibly be an unknown brand.  If it is
    /// generic ("Wireless Controller") or a short model prefix ("MX Master"),
    /// walking on to the next word invents brands such as Controller and
    /// Master.
    fn leading_word(product: &str, letter: fn(char) -> bool) -> Option<&str> {
        product.split(|c: char| !letter(c)).find(|token| !token.is_empty()).filter(|token| {
            token.len() >= 3
                && !is_noise_token(token)
                && !token.chars().any(|c| c.is_ascii_digit())
                && token.starts_with(|c: char| c.is_alphabetic())
        })
    }

    /// The brand up to 0.7.0, when a letter outside a-z ended the word: what an
    /// older version kept such a device's things under.
    pub(crate) fn cut_short(product: &str) -> Option<Self> {
        Self::leading_word(product, |c| c.is_ascii_alphanumeric()).map(Self::new)
    }
}

/// Some drivers put a bus, chipset or generic Windows class in this field.
/// Those labels say nothing about the peripheral's retail brand. Windows
/// translates its own class name, so "(Standart sistem aygıtları)" on a
/// Turkish system is the same non-answer as "Standard system devices".
pub(crate) fn credible_manufacturer(value: &str) -> Option<&str> {
    let value = value
        .trim()
        .trim_matches(|c: char| matches!(c, '(' | ')' | '[' | ']'));
    let lower = value.to_ascii_lowercase();
    if value.len() < 3
        || value.len() > 64
        || value.chars().filter(|c| c.is_ascii_alphabetic()).count() < 3
        || value.contains('\\')
        || value.contains('#')
        || lower.starts_with("standard")
        || lower.starts_with("standart ")
        || lower.contains("system devices")
        || lower.contains("sistem ayg")
        || lower.starts_with("dispositivos del sistema")
        || lower.starts_with("dispositivi di sistema")
        || lower.contains("riphériques système")
        || lower.starts_with("generic ")
        || lower.starts_with("usb ")
        || lower.starts_with("hid ")
        || lower.starts_with("bluetooth ")
        || lower.starts_with("wireless ")
        || matches!(
            lower.as_str(),
            "unknown"
                | "unknown manufacturer"
                | "manufacturer"
                | "generic"
                | "device"
                | "usb"
                | "hid"
                | "bluetooth"
                | "wireless"
                | "oem"
                | "compx"
                | "pixart"
                | "realtek"
                | "broadcom"
        )
    {
        return None;
    }
    Some(value)
}

/// The manufacturer Windows reports for a Bluetooth device, unless it is the
/// Bluetooth stack's own: Windows drives hands-free headsets itself and names
/// Microsoft as their maker. A Microsoft device says so in its name.
pub(crate) fn bluetooth_maker(manufacturer: String, name: &str) -> String {
    let named = name.to_ascii_lowercase();
    let microsoft_product = ["microsoft", "surface", "xbox"]
        .iter()
        .any(|word| named.contains(word));
    if manufacturer.trim().eq_ignore_ascii_case("microsoft") && !microsoft_product {
        String::new()
    } else {
        manufacturer
    }
}

/// Words that describe the hardware, not who made it.
fn is_noise_token(token: &str) -> bool {
    const NOISE: &[&str] = &[
        "usb",
        "hid",
        "wireless",
        "receiver",
        "dongle",
        "adapter",
        "gaming",
        "keyboard",
        "mouse",
        "headset",
        "headphone",
        "earbuds",
        "device",
        "composite",
        "control",
        "controls",
        "rgb",
        "ghz",
        "bluetooth",
        "generic",
        "input",
        "low",
        "energy",
        "pro",
        "master",
        "controller",
        "unknown",
        "standard",
        "oem",
    ];
    NOISE.iter().any(|word| token.eq_ignore_ascii_case(word))
}

fn slugify(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').to_string()
}

fn title_case(slug: &str) -> String {
    slug.split('-')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let mut c = p.chars();
            match c.next() {
                Some(f) => f.to_ascii_uppercase().to_string() + c.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::Brand;

    #[test]
    fn a_word_from_the_name_is_not_a_known_brand() {
        assert!(!Brand::classify("", "Ada's Buds").is_known());
        assert!(!Brand::generic().is_known());
        assert!(Brand::classify("", "Logi Pop Keys").is_known());
        assert!(Brand::from_vendor_id(0x291A).unwrap().is_known());
    }

    #[test]
    fn known_vendors_win_over_token_guessing() {
        assert_eq!(
            Brand::classify("Logitech", "USB Receiver").label(),
            "Logitech"
        );
        assert_eq!(Brand::classify("", "AJAZZ 2.4G 8K").label(), "Ajazz");
        assert_eq!(Brand::classify("", "Aula F75 Keyboard").label(), "Aula");
        assert_eq!(Brand::classify("", "Razer BlackShark V2").label(), "Razer");
        assert_eq!(Brand::classify("HP Inc.", "Wireless Mouse").label(), "HP");
    }

    #[test]
    fn the_bluetooth_stack_is_no_maker() {
        assert_eq!(
            super::bluetooth_maker("Microsoft".into(), "TF-Y01 Hands-Free AG"),
            ""
        );
        assert_eq!(
            super::bluetooth_maker("Microsoft".into(), "Surface Earbuds"),
            "Microsoft"
        );
        assert_eq!(super::bluetooth_maker("Sony".into(), "WH-1000XM5"), "Sony");
    }

    #[test]
    fn a_borrowed_vendor_id_needs_the_strings_to_agree() {
        // From a device report: a keyboard receiver on Apple's vendor ID.
        let clone = Brand::identify(0x05AC, "(Standart sistem aygıtları)", "F108Pro Dongle");
        assert_eq!(clone.label(), "Device");
        assert_eq!(
            Brand::identify(0x05AC, "Apple Inc.", "Magic Keyboard").label(),
            "Apple"
        );
        assert_eq!(Brand::identify(0x05AC, "", "Magic Mouse").label(), "Apple");
        // Vendor IDs nobody borrows still win over the strings.
        assert_eq!(Brand::identify(0x1532, "", "USB Receiver").label(), "Razer");
    }

    #[test]
    fn generic_oem_strings_do_not_invent_a_brand() {
        // Used to yield "4g" from the "4G" token and show it as the device name.
        for product in [
            "2.4G Wireless Receiver",
            "2.4G Wireless Device",
            "USB Gaming Keyboard",
            "Wireless Dongle",
            "Wireless Controller",
            "MX Master 3S",
            "Low Energy Device",
            "",
        ] {
            assert_eq!(
                Brand::classify("", product).label(),
                "Device",
                "product: {product}"
            );
        }
    }

    #[test]
    fn unknown_but_real_brands_are_title_cased() {
        assert_eq!(Brand::classify("", "Keychron K8 Pro").label(), "Keychron");
        assert_eq!(Brand::classify("", "Zuoya GMK87").label(), "Zuoya");
    }

    #[test]
    fn a_word_with_letters_outside_a_to_z_is_a_description_and_no_brand() {
        // Used to stop at the first such letter and yield "Kulakl".
        assert_eq!(Brand::classify("", "Kulaklık 2").label(), "Device");
        assert_eq!(Brand::classify("", "Наушники 2.4G").label(), "Device");
        assert_eq!(Brand::classify("", "Rampage Kulaklık").label(), "Rampage");
        assert_eq!(Brand::cut_short("Kulaklık 2").unwrap().label(), "Kulakl");
        assert_eq!(Brand::cut_short("Наушники 2.4G"), None);
    }

    #[test]
    fn reported_unknown_manufacturer_wins_over_model_code() {
        assert_eq!(Brand::classify("Zuoya", "GMK87").label(), "Zuoya");
        assert_eq!(Brand::classify("Zowie", "EC2-CW").label(), "Zowie");
        assert_eq!(
            Brand::classify("Acme Devices", "Mouse M7").label(),
            "Acme Devices"
        );
    }

    #[test]
    fn generic_manufacturers_and_model_codes_do_not_become_brands() {
        for manufacturer in [
            "Generic",
            "Unknown Manufacturer",
            "Standard system devices",
            "(Standart sistem aygıtları)",
            "(Standardsystemgeräte)",
            "(Dispositivos del sistema estándar)",
            "(Стандартные системные устройства)",
            "(Périphériques système standard)",
            "USB Composite Device",
            "Bluetooth Device",
            "Compx",
            "Realtek",
        ] {
            assert_eq!(
                Brand::classify(manufacturer, "GMK87").label(),
                "Device",
                "manufacturer: {manufacturer}"
            );
        }
        assert_eq!(Brand::classify("", "EC2-CW").label(), "Device");
        assert_eq!(Brand::classify("", "Pro Controller").label(), "Device");
    }
}
