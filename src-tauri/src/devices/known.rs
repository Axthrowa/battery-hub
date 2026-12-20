// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Battery of headsets and other peripherals whose vendor query is known
//! model by model, read through one small engine.
//!
//! Each `Model` names the exact USB IDs and the interface the query belongs
//! to, the request to send and how to read the reply. Nothing is sent to a
//! device that does not match an entry, and only battery *queries* are sent —
//! the same reads the vendors' own software and long-standing open-source
//! tools issue. The byte layouts are protocol facts collected by those tools
//! (HeadsetControl first of all) and re-expressed here; no code is copied.
//!
//! These models have not been tried on hardware by this project, so a reply
//! that does not decode is treated as "no reading", never as a level.

use super::hid;
use super::target::Target;
use super::{quiet, Brand, DeviceKind, DeviceReading, RANK_VENDOR};
use hidapi::DeviceInfo;
use super::hid::HidDevice;

/// What a reply said.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Level { percent: u8, charging: bool },
    /// On the charger, and the device does not say how full while it charges.
    Charging,
    /// The base station answered: the headset itself is off or out of range.
    Offline,
    /// The device was not asked, only listened to, and said nothing just then.
    /// That is usual for one that reports on its own, so it is no silence (see
    /// `quiet`): listening less often would only miss more of what it says.
    Unheard,
}

/// One query: bytes written as an output report (byte 0 is the report ID),
/// then one input report read back.
pub struct Exchange {
    pub request: &'static [u8],
    /// Pad the written report to this length (some firmware wants it whole).
    pub pad_to: usize,
    pub reply_len: usize,
}

pub struct Model {
    pub vendor_id: u16,
    pub product_ids: &'static [u16],
    pub name: &'static str,
    pub brand: &'static str,
    pub kind: DeviceKind,
    /// USB interface number the query goes to, when the model pins one.
    pub interface: Option<i32>,
    /// HID usage page of that collection, when the model pins one.
    pub usage_page: Option<u16>,
    pub exchanges: &'static [Exchange],
    /// Reads the replies (one per exchange) for this product ID.
    pub decode: fn(product_id: u16, replies: &[Vec<u8>]) -> Option<Outcome>,
    /// For a query that is not a fixed list of exchanges (a handshake, a
    /// retry, unrelated reports to skip): replaces `exchanges` and `decode`.
    pub custom: Option<fn(dev: &HidDevice, info: &DeviceInfo) -> Option<Outcome>>,
}

/// For models whose query is a `custom` procedure.
pub fn no_decode(_: u16, _: &[Vec<u8>]) -> Option<Outcome> {
    None
}

/// Linear rescale of `value` from `[min, max]` to percent, clamped.
pub fn scale(value: u8, min: u8, max: u8) -> u8 {
    if max <= min {
        return 0;
    }
    let value = value.clamp(min, max);
    ((u32::from(value - min) * 100) / u32::from(max - min)) as u8
}

pub const READ_TIMEOUT_MS: i32 = 600;

/// Drop anything already queued so the next reply read is ours.
pub fn flush(dev: &HidDevice) {
    let mut scratch = [0u8; 256];
    while matches!(dev.read_timeout(&mut scratch, 0), Ok(n) if n > 0) {}
}

/// Write `request` padded to `pad_to` as an output report.
pub fn send(dev: &HidDevice, request: &[u8], pad_to: usize) -> Option<()> {
    let mut out = request.to_vec();
    if out.len() < pad_to {
        out.resize(pad_to, 0);
    }
    dev.write(&out).ok().map(|_| ())
}

/// One input report of up to `len` bytes, or nothing within the timeout.
pub fn receive(dev: &HidDevice, len: usize) -> Option<Vec<u8>> {
    let mut reply = vec![0u8; len.max(1)];
    let n = dev.read_timeout(&mut reply, READ_TIMEOUT_MS).ok()?;
    (n > 0).then(|| {
        reply.truncate(n);
        reply
    })
}

fn run(dev: &HidDevice, exchange: &Exchange) -> Option<Vec<u8>> {
    flush(dev);
    send(dev, exchange.request, exchange.pad_to)?;
    receive(dev, exchange.reply_len)
}

pub(super) fn matches(model: &Model, t: &Target) -> bool {
    t.vendor_id == model.vendor_id
        && model.product_ids.contains(&t.product_id)
        && model.interface.is_none_or(|iface| t.interface == iface)
        && model.usage_page.is_none_or(|page| t.usage_page == page)
}

fn read_one(model: &Model, info: &DeviceInfo, dev: &HidDevice) -> Option<Outcome> {
    if let Some(custom) = model.custom {
        return custom(dev, info);
    }
    let mut replies = Vec::with_capacity(model.exchanges.len());
    for exchange in model.exchanges {
        replies.push(run(dev, exchange)?);
    }
    (model.decode)(info.product_id(), &replies)
}

/// Read every connected device that matches one of `models`.
pub fn read(models: &[Model]) -> Vec<DeviceReading> {
    let found = hid::infos(|info| models.iter().any(|m| matches(m, &Target::from(info))));
    {
        let mut out: Vec<DeviceReading> = Vec::new();
        let mut poll = quiet::Poll::new("known");
        for info in &found {
            let Some(model) = models.iter().find(|m| matches(m, &Target::from(info))) else {
                continue;
            };
            let pid = info.product_id();
            if out.iter().any(|d| d.vendor_id == model.vendor_id && d.product_id == pid) {
                continue;
            }
            let answer = poll.ask(model.vendor_id, pid, || hid::open(info.path()), |dev| read_one(model, info, &dev));
            let reading = match answer {
                Some(Outcome::Level { percent, charging }) => {
                    DeviceReading::ok(Brand::new(model.brand), model.name, "2.4 GHz", percent.min(100), charging)
                        .ranked(RANK_VENDOR)
                }
                Some(Outcome::Charging) => DeviceReading {
                    charging: true,
                    ..DeviceReading::without_battery(Brand::new(model.brand), model.name, "2.4 GHz")
                }
                .ranked(RANK_VENDOR),
                Some(Outcome::Offline) => DeviceReading::failed(
                    Brand::new(model.brand),
                    model.name,
                    "2.4 GHz",
                    "The base station answered, but the headset is off.",
                    true,
                ),
                // No decodable answer from this collection: another one of
                // the same device may still match, so do not record it.
                Some(Outcome::Unheard) | None => continue,
            };
            out.push(reading.measured_on(model.vendor_id, pid).of_kind(model.kind));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_maps_and_clamps() {
        assert_eq!(scale(2, 0, 4), 50);
        assert_eq!(scale(4, 0, 4), 100);
        assert_eq!(scale(9, 0, 4), 100);
        assert_eq!(scale(0x64, 0x64, 0x9A), 0);
        assert_eq!(scale(0x9A, 0x64, 0x9A), 100);
        assert_eq!(scale(0x50, 0x64, 0x9A), 0, "below the range is empty, not wrapped");
        assert_eq!(scale(5, 5, 5), 0);
    }
}
