// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Battery queries from the signed rule file (`remote_queries`): the same
//! request-and-reply reads as `known`, written as data so a new model can be
//! added without an app release.
//!
//! A rule names exact USB ids, the bytes of one request (an output or feature
//! report), and where the level sits in the reply. It cannot run code, loop,
//! or send more than one request. A rule is used only for hardware that is
//! plugged in and that no dedicated reader covers, and a reply that does not
//! match the rule's pattern is "no reading", never a level.

use std::sync::{Mutex, OnceLock};

use serde::Deserialize;

use super::hid::{self, HidDevice};
use super::known::{flush, receive, scale, send};
use super::{quiet, Brand, DeviceKind, DeviceReading, RANK_VENDOR};
use hidapi::DeviceInfo;

/// Longest report a rule may send or read: every vendor frame we know fits.
const MAX_REPORT: usize = 64;
const MAX_ATTEMPTS: u8 = 16;

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ReportKind {
    Output,
    Feature,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Request {
    pub report: ReportKind,
    /// Byte 0 is the report ID.
    pub bytes: Vec<u8>,
    #[serde(default)]
    pub pad_to: usize,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Level {
    pub at: usize,
    #[serde(default)]
    pub min: u8,
    #[serde(default = "hundred")]
    pub max: u8,
}

fn hundred() -> u8 {
    100
}

/// A flag: set when `reply[at] & mask` is not zero.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Flag {
    pub at: usize,
    pub mask: u8,
}

/// The device is off when `reply[at] == value`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Offline {
    pub at: usize,
    pub value: u8,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Reply {
    /// `input` reads input reports; `feature` reads back feature report
    /// `feature_id` instead.
    pub report: ReplyKind,
    #[serde(default)]
    pub feature_id: u8,
    pub length: usize,
    /// Input reports to read before giving up (others may come between).
    #[serde(default = "one")]
    pub attempts: u8,
    /// The reply's first bytes; `null` matches anything.
    pub pattern: Vec<Option<u8>>,
    pub level: Level,
    #[serde(default)]
    pub charging: Option<Flag>,
    #[serde(default)]
    pub offline: Option<Offline>,
}

fn one() -> u8 {
    1
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ReplyKind {
    Input,
    Feature,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Rule {
    pub name: String,
    pub brand: String,
    pub kind: Kind,
    pub vendor_id: u16,
    pub product_ids: Vec<u16>,
    #[serde(default)]
    pub interface: Option<i32>,
    #[serde(default)]
    pub usage_page: Option<u16>,
    pub request: Request,
    pub reply: Reply,
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Headset,
    Mouse,
    Keyboard,
    Speaker,
    Gamepad,
    Device,
}

impl From<Kind> for DeviceKind {
    fn from(kind: Kind) -> Self {
        match kind {
            Kind::Headset => DeviceKind::Headset,
            Kind::Mouse => DeviceKind::Mouse,
            Kind::Keyboard => DeviceKind::Keyboard,
            Kind::Speaker => DeviceKind::Speaker,
            Kind::Gamepad => DeviceKind::Gamepad,
            Kind::Device => DeviceKind::Device,
        }
    }
}

impl Rule {
    /// Why this rule cannot be used, or `Ok`. Checked on load, so a bad rule
    /// is dropped once instead of failing every poll.
    pub fn validate(&self) -> Result<(), String> {
        let r = &self.reply;
        let fits = |at: usize| at < r.length;
        if self.name.trim().is_empty() || self.product_ids.is_empty() {
            return Err("a rule needs a name and product ids".into());
        }
        if self.request.bytes.is_empty() || self.request.bytes.len() > MAX_REPORT || self.request.pad_to > MAX_REPORT {
            return Err("request must be 1–64 bytes".into());
        }
        if r.length == 0 || r.length > MAX_REPORT || r.attempts == 0 || r.attempts > MAX_ATTEMPTS {
            return Err("reply must be 1–64 bytes, 1–16 attempts".into());
        }
        if r.pattern.is_empty() || r.pattern.len() > r.length || !r.pattern.iter().any(Option::is_some) {
            return Err("reply pattern must pin at least one byte".into());
        }
        if !fits(r.level.at) || r.level.max <= r.level.min {
            return Err("level byte out of the reply or empty range".into());
        }
        if r.charging.as_ref().is_some_and(|f| !fits(f.at) || f.mask == 0) || r.offline.as_ref().is_some_and(|o| !fits(o.at)) {
            return Err("flag byte out of the reply".into());
        }
        // Without a target the bytes would go to every collection of the device,
        // the standard mouse and keyboard ones included. hidapi reports -1 for
        // collections with no interface number, so that names nothing either.
        if self.interface.is_none_or(|i| i < 0) && self.usage_page.is_none_or(|p| p < 0xFF00) {
            return Err("a rule needs an interface or a vendor usage page".into());
        }
        Ok(())
    }

    fn matches(&self, info: &DeviceInfo) -> bool {
        info.vendor_id() == self.vendor_id
            && self.product_ids.contains(&info.product_id())
            && self.interface.is_none_or(|iface| info.interface_number() == iface)
            && self.usage_page.is_none_or(|page| info.usage_page() == page)
    }
}

/// What one reply says under `rule`.
#[derive(Debug, PartialEq, Eq)]
enum Decoded {
    Level { percent: u8, charging: bool },
    Offline,
}

fn decode(reply: &Reply, frame: &[u8]) -> Option<Decoded> {
    let pinned = reply.pattern.iter().enumerate().all(|(i, want)| want.is_none_or(|b| frame.get(i) == Some(&b)));
    if !pinned {
        return None;
    }
    if reply.offline.as_ref().is_some_and(|o| frame.get(o.at) == Some(&o.value)) {
        return Some(Decoded::Offline);
    }
    let raw = *frame.get(reply.level.at)?;
    if raw > reply.level.max {
        return None;
    }
    let charging = reply.charging.as_ref().is_some_and(|f| frame.get(f.at).is_some_and(|b| b & f.mask != 0));
    Some(Decoded::Level { percent: scale(raw, reply.level.min, reply.level.max), charging })
}

fn ask(rule: &Rule, dev: &HidDevice) -> Option<Decoded> {
    flush(dev);
    let mut request = rule.request.bytes.clone();
    request.resize(request.len().max(rule.request.pad_to), 0);
    match rule.request.report {
        ReportKind::Output => send(dev, &request, 0)?,
        ReportKind::Feature => dev.send_feature_report(&request).ok()?,
    }
    let reply = &rule.reply;
    if reply.report == ReplyKind::Feature {
        let mut buf = vec![0u8; reply.length];
        if let Some(first) = buf.first_mut() {
            *first = reply.feature_id;
        }
        let n = dev.get_feature_report(&mut buf).ok()?;
        buf.truncate(n);
        return decode(reply, &buf);
    }
    (0..reply.attempts).find_map(|_| receive(dev, reply.length).and_then(|frame| decode(reply, &frame)))
}

fn rules() -> &'static Mutex<Vec<Rule>> {
    static RULES: OnceLock<Mutex<Vec<Rule>>> = OnceLock::new();
    RULES.get_or_init(|| Mutex::new(Vec::new()))
}

/// Replace the rules in use with `list`, dropping any that do not validate.
pub fn set_remote(mut list: Vec<Rule>) {
    list.retain(|rule| match rule.validate() {
        Ok(()) => true,
        Err(err) => {
            super::diagnostics::emit_line(&format!("[rules] {} refused: {err}", rule.name));
            false
        }
    });
    if let Ok(mut current) = rules().lock() {
        *current = list;
    }
}

/// Read every plugged-in device a rule names and no dedicated reader covers.
pub fn read_all() -> Vec<DeviceReading> {
    let list = rules().lock().map(|l| l.clone()).unwrap_or_default();
    if list.is_empty() {
        return Vec::new();
    }
    let found = hid::infos(|info| !hid::covered_by_a_reader(info.vendor_id()) && list.iter().any(|r| r.matches(info)));
    let mut out: Vec<DeviceReading> = Vec::new();
    let mut poll = quiet::Poll::new("rules");
    for info in &found {
        let Some(rule) = list.iter().find(|r| r.matches(info)) else {
            continue;
        };
        let pid = info.product_id();
        if out.iter().any(|d| d.vendor_id == rule.vendor_id && d.product_id == pid) {
            continue;
        }
        let Some(decoded) = poll.ask(rule.vendor_id, pid, || hid::open(info.path()), |dev| ask(rule, &dev)) else {
            continue;
        };
        let brand = Brand::new(&rule.brand);
        let reading = match decoded {
            Decoded::Level { percent, charging } => DeviceReading::ok(brand, &rule.name, "2.4 GHz", percent, charging),
            Decoded::Offline => DeviceReading::failed(brand, &rule.name, "2.4 GHz", "The receiver answered, but the device is off.", true),
        };
        out.push(reading.ranked(RANK_VENDOR).measured_on(rule.vendor_id, pid).of_kind(rule.kind.into()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mchose() -> Rule {
        serde_json::from_value(serde_json::json!({
            "name": "X9", "brand": "MCHOSE", "kind": "headset",
            "vendorId": 0x1234, "productIds": [0x5678], "interface": 3,
            "request": { "report": "output", "bytes": [0x55, 0x65, 0x01], "padTo": 64 },
            "reply": { "report": "input", "length": 64, "attempts": 8,
                       "pattern": [0x55, 0x65, null, 0x02],
                       "level": { "at": 2 },
                       "charging": { "at": 4, "mask": 1 },
                       "offline": { "at": 2, "value": 255 } }
        }))
        .unwrap()
    }

    #[test]
    fn a_reply_is_read_only_when_its_pattern_matches() {
        let reply = &mchose().reply;
        assert_eq!(decode(reply, &[0x55, 0x65, 80, 0x02, 0x01]), Some(Decoded::Level { percent: 80, charging: true }));
        assert_eq!(decode(reply, &[0x55, 0x65, 0xFF, 0x02, 0]), Some(Decoded::Offline));
        assert_eq!(decode(reply, &[0x55, 0x66, 80, 0x02]), None, "another report");
        assert_eq!(decode(reply, &[0x55, 0x65, 120, 0x02]), None, "above the range is no level");
        assert_eq!(decode(reply, &[0x55, 0x65]), None, "too short");
    }

    #[test]
    fn levels_are_scaled_from_the_rule_range() {
        let mut rule = mchose();
        rule.reply.level = Level { at: 2, min: 0, max: 4 };
        assert_eq!(decode(&rule.reply, &[0x55, 0x65, 2, 0x02, 0]), Some(Decoded::Level { percent: 50, charging: false }));
    }

    #[test]
    fn rules_that_could_misbehave_are_refused() {
        assert!(mchose().validate().is_ok());
        let mut anywhere = mchose();
        anywhere.interface = None;
        assert!(anywhere.validate().is_err(), "a rule must say which interface it writes to");
        anywhere.interface = Some(-1);
        assert!(anywhere.validate().is_err(), "-1 is no interface number");
        anywhere.interface = None;
        anywhere.usage_page = Some(0x0001);
        assert!(anywhere.validate().is_err(), "a standard page is no vendor collection");
        anywhere.usage_page = Some(0xFF00);
        assert!(anywhere.validate().is_ok());
        let mut long = mchose();
        long.request.bytes = vec![0; 65];
        assert!(long.validate().is_err());
        let mut loose = mchose();
        loose.reply.pattern = vec![None, None];
        assert!(loose.validate().is_err(), "a pattern that matches anything");
        let mut outside = mchose();
        outside.reply.level.at = 64;
        assert!(outside.validate().is_err());
        let unknown = serde_json::from_value::<Rule>(serde_json::json!({
            "name": "X", "brand": "Y", "kind": "mouse", "vendorId": 1, "productIds": [2],
            "request": { "report": "output", "bytes": [1] },
            "reply": { "report": "input", "length": 8, "pattern": [1], "level": { "at": 1 } },
            "script": "anything"
        }));
        assert!(unknown.is_err(), "unknown fields are refused");
    }
}
