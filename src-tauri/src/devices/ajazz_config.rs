// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Sensor settings of mice on RongYuan firmware (VID 0x3151): the Ajazz AJ159
//! APEX and the many other brands the same chip ships under.
//!
//! Frames are 64-byte feature reports on the usage page 0xFFFF / usage 2
//! collection. Mouse commands carry the "Bit7" checksum: bytes 0..=6 summed,
//! `0xFF - sum` stored at byte 7. A reply echoes the command in byte 0.
//!
//! Through the 2.4 GHz receiver a mouse command is relayed:
//! 1. poll the receiver status `0xF7` until byte 5 says it will relay,
//! 2. select the mouse with `[0xF6, 5]`,
//! 3. send the mouse frame,
//! 4. poll `0xF7` until byte 0 says a reply is waiting,
//! 5. release it with `0xFC`, and read it.
//!
//! On the cable the frame is sent and read directly.
//!
//! A mouse is only written after it has answered a GET with the command
//! echoed, so firmware that does not speak this command set is never sent a
//! SET. The only SETs are the two option writes (`0x53`, `0x54`), each built
//! from the mouse's own reply. The firmware also has reset, flash erase and
//! bootloader opcodes; nothing in this module can produce them.
//!
//! A SET replaces the whole block in flash, so it is only sent when something
//! changes, and built only from bytes the mouse gave twice in a row. Through
//! the receiver the other block is asked for in between: a dropped relay hands
//! back the receiver's previous reply, which would otherwise confirm itself.

use super::mouse::{MouseChange, MouseConfig};
use super::hid::HidDevice;
use std::thread;
use std::time::{Duration, Instant};

const FRAME_LEN: usize = 64;

/// `FEA_CMD_MOUSE_GET_OPTIONPARAM0`: profile, report rate, lighting, sleep.
const CMD_GET_OPTION0: u8 = 0xD3;
/// `FEA_CMD_MOUSE_GET_OPTIONPARAM1`: DPI stages, active stage, stage colours.
const CMD_GET_OPTION1: u8 = 0xD4;
const CMD_SET_OPTION0: u8 = 0x53;
const CMD_SET_OPTION1: u8 = 0x54;

const RX_STATUS: u8 = 0xF7;
const RX_SELECT: u8 = 0xF6;
const RX_RELEASE: u8 = 0xFC;
const RX_TARGET_MOUSE: u8 = 5;

/// Status byte meanings, from the receiver's `0xF7` reply.
const STATUS_REPLY_WAITING: usize = 0;
const STATUS_ACCEPTS_RELAY: usize = 5;

const RELAY_POLLS: u32 = 5;
const RELAY_POLL_GAP: Duration = Duration::from_millis(100);
const DIRECT_SETTLE: Duration = Duration::from_millis(20);

/// The firmware keeps eight DPI slots; a zero slot is switched off.
const DPI_SLOTS: usize = 8;

fn with_checksum(bytes: &[u8]) -> [u8; FRAME_LEN] {
    let mut frame = [0u8; FRAME_LEN];
    for (slot, byte) in frame.iter_mut().zip(bytes) {
        *slot = *byte;
    }
    let sum = frame[..7].iter().fold(0u8, |acc, b| acc.wrapping_add(*b));
    frame[7] = 0xFF - sum;
    frame
}

fn send(dev: &HidDevice, frame: &[u8; FRAME_LEN]) -> bool {
    let mut out = [0u8; FRAME_LEN + 1];
    out[1..].copy_from_slice(frame);
    dev.send_feature_report(&out).is_ok()
}

/// The collection has been seen answering on report ID 0 and 5; the leading
/// byte hidapi returns is that ID, not part of the frame.
fn read(dev: &HidDevice) -> Option<[u8; FRAME_LEN]> {
    for report_id in [0x00, 0x05] {
        let mut buf = [0u8; FRAME_LEN + 1];
        buf[0] = report_id;
        if let Ok(n) = dev.get_feature_report(&mut buf) {
            if n > 8 {
                let mut frame = [0u8; FRAME_LEN];
                frame.copy_from_slice(&buf[1..]);
                return Some(frame);
            }
        }
    }
    None
}

fn receiver_status(dev: &HidDevice) -> Option<[u8; FRAME_LEN]> {
    if !send(dev, &with_checksum(&[RX_STATUS])) {
        return None;
    }
    thread::sleep(Duration::from_millis(30));
    read(dev)
}

fn wait_for_status(dev: &HidDevice, byte: usize) -> bool {
    for _ in 0..RELAY_POLLS {
        if receiver_status(dev).is_some_and(|status| status.get(byte) == Some(&1)) {
            return true;
        }
        thread::sleep(RELAY_POLL_GAP);
    }
    false
}

fn relayed(dev: &HidDevice, frame: &[u8; FRAME_LEN]) -> Option<[u8; FRAME_LEN]> {
    if !wait_for_status(dev, STATUS_ACCEPTS_RELAY) {
        return None;
    }
    if !send(dev, &with_checksum(&[RX_SELECT, RX_TARGET_MOUSE])) || !send(dev, frame) {
        return None;
    }
    if !wait_for_status(dev, STATUS_REPLY_WAITING) {
        return None;
    }
    if !send(dev, &with_checksum(&[RX_RELEASE])) {
        return None;
    }
    thread::sleep(Duration::from_millis(20));
    read(dev)
}

/// A SET through the receiver leaves no reply behind.
fn relayed_set(dev: &HidDevice, frame: &[u8; FRAME_LEN]) -> bool {
    wait_for_status(dev, STATUS_ACCEPTS_RELAY)
        && send(dev, &with_checksum(&[RX_SELECT, RX_TARGET_MOUSE]))
        && send(dev, frame)
}

fn set(dev: &HidDevice, via_receiver: bool, frame: &[u8; FRAME_LEN]) -> bool {
    let sent = if via_receiver {
        relayed_set(dev, frame)
    } else {
        send(dev, frame)
    };
    // The mouse commits to flash; give it a moment before the read-back.
    thread::sleep(Duration::from_millis(if via_receiver { 150 } else { 60 }));
    sent
}

fn direct(dev: &HidDevice, frame: &[u8; FRAME_LEN]) -> Option<[u8; FRAME_LEN]> {
    if !send(dev, frame) {
        return None;
    }
    thread::sleep(DIRECT_SETTLE);
    read(dev)
}

/// Ask the mouse and accept only its own answer: a dropped relay hands back
/// the receiver's previous reply, which does not echo the command.
fn query(dev: &HidDevice, via_receiver: bool, bytes: &[u8]) -> Option<[u8; FRAME_LEN]> {
    let frame = with_checksum(bytes);
    let reply = if via_receiver {
        relayed(dev, &frame)
    } else {
        direct(dev, &frame)
    }?;
    (reply[0] == frame[0]).then_some(reply)
}

const SILENT: &str = "the mouse did not answer";
const UNSETTLED: &str = "the mouse did not give the same answer twice; nothing was changed";

/// A reply good enough to write back: the same GET, asked up to three times,
/// until two answers in a row would be written back the same. The bytes a SET
/// leaves out are not compared, as nothing says they hold still.
pub fn settled(dev: &HidDevice, via_receiver: bool, bytes: &[u8]) -> Result<[u8; FRAME_LEN], &'static str> {
    let rate_block = bytes.first() == Some(&CMD_GET_OPTION0);
    let other = if rate_block { CMD_GET_OPTION1 } else { CMD_GET_OPTION0 };
    let written = |reply: &[u8; FRAME_LEN]| {
        if rate_block {
            option0_frame(reply, reply[9])
        } else {
            option1_frame(reply, 0, reply[2], None)
        }
    };
    let mut last = None;
    let mut failure = SILENT;
    for _ in 0..3 {
        // Its answer is of no use beyond this: without it the receiver may
        // still hold the first reply, so that one cannot be confirmed any more.
        if via_receiver && last.is_some() && query(dev, via_receiver, &[other]).is_none() {
            last = None;
        }
        let reply = query(dev, via_receiver, bytes);
        if let Some(reply) = reply {
            if last.is_some_and(|last| written(&last) == written(&reply)) {
                return Ok(reply);
            }
            failure = UNSETTLED;
        }
        last = reply;
    }
    Err(failure)
}

const RATE_CODES: [(u16, u8); 7] = [
    (8000, 129),
    (4000, 130),
    (2000, 132),
    (1000, 1),
    (500, 2),
    (250, 4),
    (125, 8),
];

fn rate_hz(code: u8) -> Option<u16> {
    RATE_CODES.iter().find(|(_, c)| *c == code).map(|(hz, _)| *hz)
}

fn rate_code(hz: u16) -> Option<u8> {
    RATE_CODES.iter().find(|(h, _)| *h == hz).map(|(_, code)| *code)
}

/// Option 0 carries the active profile at byte 8 and the rate code at byte 9.
fn parse_option0(reply: &[u8; FRAME_LEN]) -> (u8, Option<u16>) {
    (reply[8], rate_hz(reply[9]))
}

/// Option 1: active stage at byte 2, stage count at byte 3, then eight u16 LE
/// X values from byte 8 (the eight Y values that follow mirror them).
fn parse_option1(reply: &[u8; FRAME_LEN]) -> Option<(u8, Vec<u16>)> {
    let count = usize::from(reply[3]).clamp(1, DPI_SLOTS);
    let stages: Vec<u16> = (0..count)
        .map(|slot| match reply.get(8 + slot * 2..10 + slot * 2) {
            Some(&[lo, hi]) => u16::from_le_bytes([lo, hi]),
            _ => 0,
        })
        .collect();
    if stages.iter().all(|dpi| *dpi == 0) {
        return None;
    }
    Some((reply[2], stages))
}

/// What a model accepts. The AJ159 APEX limits come from the vendor's own
/// device table; any other model has none, so it is shown but never changed.
struct Limits {
    max_dpi: u16,
    receiver_rates: &'static [u16],
    cable_rates: &'static [u16],
}

const RATES_8K: &[u16] = &[125, 250, 500, 1000, 2000, 4000, 8000];
const RATES_1K: &[u16] = &[125, 250, 500, 1000];

fn limits(product_id: u16) -> Option<Limits> {
    match product_id {
        0x5007 | 0x5008 | 0x4026 => Some(Limits {
            max_dpi: 42_000,
            receiver_rates: RATES_8K,
            cable_rates: RATES_1K,
        }),
        _ => None,
    }
}

/// Whether this model's settings may be changed, not only shown.
pub fn writable(product_id: u16) -> bool {
    limits(product_id).is_some()
}

fn dpi_ranges(max: u16) -> Vec<[u16; 3]> {
    // The vendor slider doubles its step past 10 000; both are multiples of 50.
    if max <= 10_000 {
        vec![[50, max, 50]]
    } else {
        vec![[50, 10_000, 50], [10_100, max, 100]]
    }
}

pub fn target(product_id: u16) -> String {
    format!("ajazz:{product_id:04x}")
}

pub fn read_config(dev: &HidDevice, via_receiver: bool, product_id: u16) -> Option<MouseConfig> {
    let (profile, polling_hz) = parse_option0(&query(dev, via_receiver, &[CMD_GET_OPTION0])?);
    // The vendor's driver falls back to profile 0 when the byte is out of range.
    let profile = if profile > 8 { 0 } else { profile };
    let (stage, stages) = parse_option1(&query(dev, via_receiver, &[CMD_GET_OPTION1, profile])?)?;
    let dpi = stages
        .get(usize::from(stage))
        .copied()
        .filter(|dpi| *dpi != 0);
    let limits = limits(product_id);
    let rates = limits.as_ref().map(|l| if via_receiver { l.receiver_rates } else { l.cable_rates });
    Some(MouseConfig {
        target: target(product_id),
        dpi,
        stage: Some(stage),
        stages,
        dpi_ranges: limits.map(|l| dpi_ranges(l.max_dpi)).unwrap_or_default(),
        polling_hz,
        polling_choices: rates.unwrap_or_default().to_vec(),
        volatile: false,
        verified: true,
        buttons: Vec::new(),
    })
}

/// Rebuild option 0 from the mouse's own reply with one byte changed: the
/// offsets are exactly the ones the vendor's driver writes, so lighting,
/// sleep, button mapping and lift-off go back as they came.
fn option0_frame(reply: &[u8; FRAME_LEN], rate: u8) -> [u8; FRAME_LEN] {
    let mut bytes = [0u8; FRAME_LEN];
    bytes[0] = CMD_SET_OPTION0;
    for range in [8..11, 12..17, 24..48, 50..61] {
        if let (Some(to), Some(from)) = (bytes.get_mut(range.clone()), reply.get(range)) {
            to.copy_from_slice(from);
        }
    }
    bytes[9] = rate;
    with_checksum(&bytes)
}

/// Rebuild option 1 with a new active stage and, optionally, a new value for
/// it on both axes; the other stages and every stage colour are kept.
fn option1_frame(reply: &[u8; FRAME_LEN], profile: u8, stage: u8, dpi: Option<u16>) -> [u8; FRAME_LEN] {
    let mut bytes = [0u8; FRAME_LEN];
    bytes[0] = CMD_SET_OPTION1;
    bytes[1] = profile;
    bytes[2] = stage;
    bytes[3] = reply[3];
    bytes[8..].copy_from_slice(&reply[8..]);
    if let Some(dpi) = dpi {
        let slot = usize::from(stage);
        let value = dpi.to_le_bytes();
        // A stage past the eight slots has nowhere to go; the frame keeps the old values.
        for at in [8 + slot * 2, 24 + slot * 2] {
            if let Some(to) = bytes.get_mut(at..at + 2) {
                to.copy_from_slice(&value);
            }
        }
    }
    with_checksum(&bytes)
}

/// Which of the settings asked for a read-back does not show; `stage` is the
/// one a DPI went to. Nothing else is compared, as the mouse's own button may
/// have moved it.
fn kept(config: &MouseConfig, change: &MouseChange, stage: u8) -> Vec<&'static str> {
    let mut kept = Vec::new();
    if change.polling_hz.is_some_and(|hz| config.polling_hz != Some(hz)) {
        kept.push("report rate");
    }
    if change.stage.is_some_and(|stage| config.stage != Some(stage)) {
        kept.push("DPI stage");
    }
    if change.dpi.is_some_and(|dpi| config.stages.get(usize::from(stage)) != Some(&dpi)) {
        kept.push("DPI");
    }
    kept
}

/// Apply a change that `mouse::validate` has accepted against `current`, then
/// read the mouse back so the caller shows what it actually holds.
pub fn write(
    dev: &HidDevice,
    via_receiver: bool,
    product_id: u16,
    current: &MouseConfig,
    change: &MouseChange,
) -> Result<MouseConfig, String> {
    // Both blocks are read and checked before either is sent, so a bad reply
    // never leaves half of a change behind.
    let option0 = settled(dev, via_receiver, &[CMD_GET_OPTION0])?;
    let profile = option0[8];
    if profile > 8 || rate_hz(option0[9]).is_none() {
        return Err("the mouse reported an impossible profile or rate; nothing was changed".into());
    }
    let mut rate_frame = None;
    if let Some(hz) = change.polling_hz {
        let code = rate_code(hz).ok_or("unsupported rate")?;
        rate_frame = (code != option0[9]).then(|| option0_frame(&option0, code));
    }
    let mut stage = 0;
    let mut dpi_frame = None;
    if change.dpi.is_some() || change.stage.is_some() {
        let option1 = settled(dev, via_receiver, &[CMD_GET_OPTION1, profile])?;
        // A count `parse_option1` had to correct is as garbled as an empty table.
        let (active, stages) = parse_option1(&option1)
            .filter(|(active, stages)| stages.len() == usize::from(option1[3]) && usize::from(*active) < stages.len())
            .ok_or("the mouse reported an impossible DPI stage table; nothing was changed")?;
        stage = change.stage.unwrap_or(active);
        let held = stages.get(usize::from(stage)).ok_or("no such stage")?;
        if *held == 0 && change.dpi.is_none() {
            return Err(format!("stage {} is switched off", stage + 1));
        }
        let frame = option1_frame(&option1, profile, stage, change.dpi);
        dpi_frame = (stage != active || frame[8..] != option1[8..]).then_some(frame);
    }

    if rate_frame.is_none() && dpi_frame.is_none() {
        // The mouse already holds it. With nothing sent there is no re-link to
        // wait out, and `current` still stands if this one read is missed.
        return Ok(read_config(dev, via_receiver, product_id).unwrap_or_else(|| current.clone()));
    }
    // The rate goes last: the mouse re-links after it and could miss a SET.
    if dpi_frame.is_some_and(|frame| !set(dev, via_receiver, &frame)) {
        return Err("the DPI could not be sent".into());
    }
    if rate_frame.is_some_and(|frame| !set(dev, via_receiver, &frame)) {
        return Err("the rate could not be sent".into());
    }
    // After a rate change the mouse re-links to its receiver before it answers,
    // and its first answer may still be the old setting.
    let (mut silent, mut old) = (0, 0);
    loop {
        if let Some(config) = read_config(dev, via_receiver, product_id) {
            let kept = kept(&config, change, stage);
            if kept.is_empty() {
                return Ok(config);
            }
            old += 1;
            if old == 2 {
                return Err(format!("the mouse kept its old {}", kept.join(" and ")));
            }
        } else {
            silent += 1;
        }
        if silent == 5 {
            return Err("the mouse did not answer after the change".into());
        }
        thread::sleep(Duration::from_millis(800));
    }
}

/// How long a read is trusted before the mouse is asked again. A DPI button
/// press changes the stage, so this cannot be forever; each read costs a few
/// hundred milliseconds of relay traffic, so it cannot be every poll either.
pub const REFRESH_AFTER: Duration = Duration::from_secs(30);

pub fn is_stale(read_at: Option<Instant>) -> bool {
    read_at.is_none_or(|at| at.elapsed() >= REFRESH_AFTER)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bit7_checksum_covers_the_first_seven_bytes() {
        let frame = with_checksum(&[CMD_GET_OPTION1, 2]);
        assert_eq!(frame[7], 0xFF - 0xD4u8.wrapping_add(2));
        let sum = frame[..8].iter().fold(0u8, |acc, b| acc.wrapping_add(*b));
        assert_eq!(sum, 0xFF, "bytes 0..=7 always sum to 0xFF");
        assert!(frame[8..].iter().all(|b| *b == 0));
    }

    #[test]
    fn rate_codes_match_the_vendor_table() {
        assert_eq!(rate_hz(1), Some(1000));
        assert_eq!(rate_hz(8), Some(125));
        assert_eq!(rate_hz(129), Some(8000));
        assert_eq!(rate_hz(132), Some(2000));
        assert_eq!(rate_hz(0), None);
    }

    #[test]
    fn option1_reads_stages_and_the_active_one() {
        let mut reply = [0u8; FRAME_LEN];
        reply[0] = CMD_GET_OPTION1;
        reply[2] = 1;
        reply[3] = 4;
        for (slot, dpi) in [800u16, 1600, 3200, 0].iter().enumerate() {
            reply[8 + slot * 2..10 + slot * 2].copy_from_slice(&dpi.to_le_bytes());
        }
        let (stage, stages) = parse_option1(&reply).unwrap();
        assert_eq!(stage, 1);
        assert_eq!(stages, vec![800, 1600, 3200, 0]);
    }

    #[test]
    fn option0_write_changes_only_the_rate() {
        let mut reply = [0u8; FRAME_LEN];
        for (i, b) in reply.iter_mut().enumerate() {
            *b = i as u8;
        }
        reply[0] = CMD_GET_OPTION0;
        let frame = option0_frame(&reply, 129);
        assert_eq!(frame[0], CMD_SET_OPTION0);
        assert_eq!(frame[9], 129);
        assert_eq!(frame[8], 8, "profile kept");
        assert_eq!(&frame[24..48], &reply[24..48], "lighting and sleep kept");
        assert_eq!(&frame[50..61], &reply[50..61]);
        assert_eq!(frame[11], 0, "the driver always writes 0 here");
        assert!(frame[1..7].iter().all(|b| *b == 0));
        assert_eq!(frame[..8].iter().fold(0u8, |a, b| a.wrapping_add(*b)), 0xFF);
    }

    #[test]
    fn option1_write_keeps_other_stages_and_colours() {
        let mut reply = [0u8; FRAME_LEN];
        reply[0] = CMD_GET_OPTION1;
        reply[2] = 2;
        reply[3] = 8;
        for (slot, dpi) in [800u16, 1200, 1600, 1950].iter().enumerate() {
            reply[8 + slot * 2..10 + slot * 2].copy_from_slice(&dpi.to_le_bytes());
            reply[24 + slot * 2..26 + slot * 2].copy_from_slice(&dpi.to_le_bytes());
        }
        reply[40..64].fill(0xAB);
        let frame = option1_frame(&reply, 0, 1, Some(3200));
        assert_eq!((frame[0], frame[1], frame[2], frame[3]), (CMD_SET_OPTION1, 0, 1, 8));
        let (stage, stages) = parse_option1(&frame).unwrap();
        assert_eq!(stage, 1);
        assert_eq!(stages[..4], [800, 3200, 1600, 1950]);
        assert_eq!(u16::from_le_bytes([frame[26], frame[27]]), 3200, "Y follows X");
        assert!(frame[40..64].iter().all(|b| *b == 0xAB));
    }

    fn option0(hz: u16) -> [u8; FRAME_LEN] {
        let mut reply = [0u8; FRAME_LEN];
        reply[0] = CMD_GET_OPTION0;
        reply[9] = rate_code(hz).unwrap();
        reply[24..48].fill(0xCD);
        reply
    }

    fn option1(stages: &[u16], active: u8) -> [u8; FRAME_LEN] {
        let mut reply = [0u8; FRAME_LEN];
        reply[0] = CMD_GET_OPTION1;
        reply[2] = active;
        reply[3] = stages.len() as u8;
        for (slot, dpi) in stages.iter().enumerate() {
            for at in [8 + slot * 2, 24 + slot * 2] {
                reply[at..at + 2].copy_from_slice(&dpi.to_le_bytes());
            }
        }
        reply
    }

    /// A mouse on its cable. It answers `D3` with `option0` in turn, staying
    /// on the last one. It takes a `53`/`54` over, but answers `D3` from before
    /// the change `stale` more times; at `KEPT` it never takes one over.
    fn scripted(
        option0: Vec<[u8; FRAME_LEN]>,
        mut option1: [u8; FRAME_LEN],
        stale: usize,
    ) -> impl FnMut(&[u8]) -> Option<Vec<u8>> + Send {
        let mut option0 = std::collections::VecDeque::from(option0);
        move |sent| {
            let frame = &sent[1..];
            let reply = match frame[0] {
                CMD_GET_OPTION0 if option0.len() > 1 => option0.pop_front().unwrap(),
                CMD_GET_OPTION0 => option0[0],
                CMD_GET_OPTION1 => option1,
                CMD_SET_OPTION0 => {
                    let held = *option0.back().unwrap();
                    let mut taken = held;
                    taken[8..].copy_from_slice(&frame[8..]);
                    option0 = std::iter::repeat_n(held, stale).chain((stale < KEPT).then_some(taken)).collect();
                    return None;
                }
                CMD_SET_OPTION1 => {
                    if stale < KEPT {
                        option1[2..4].copy_from_slice(&frame[2..4]);
                        option1[8..].copy_from_slice(&frame[8..]);
                    }
                    return None;
                }
                other => panic!("unexpected command {other:#04x}"),
            };
            Some([&[0u8][..], &reply].concat())
        }
    }

    /// The same mouse behind its receiver, which relays one selected frame at a
    /// time and hands over whatever reply it holds. `drops(command, n)` loses
    /// the mouse's answer to the n-th frame of that command, counted from 1.
    fn relaying(
        mut mouse: impl FnMut(&[u8]) -> Option<Vec<u8>> + Send + 'static,
        drops: impl Fn(u8, usize) -> bool + Send + 'static,
    ) -> (HidDevice, crate::devices::hid::Sent) {
        let mut held = None;
        let mut selected = false;
        let mut relayed = std::collections::HashMap::new();
        HidDevice::fake(move |sent| match sent[1] {
            RX_STATUS => {
                let mut status = vec![0u8; FRAME_LEN + 1];
                status[1 + STATUS_REPLY_WAITING] = 1;
                status[1 + STATUS_ACCEPTS_RELAY] = 1;
                Some(status)
            }
            RX_SELECT => {
                selected = sent[2] == RX_TARGET_MOUSE;
                None
            }
            RX_RELEASE => held.clone(),
            command => {
                assert!(std::mem::take(&mut selected), "{command:#04x} was sent without selecting the mouse");
                let n = relayed.entry(command).or_insert(0);
                *n += 1;
                if !drops(command, *n) {
                    if let Some(reply) = mouse(sent) {
                        held = Some(reply);
                    }
                }
                None
            }
        })
    }

    /// Far more stale answers than a write ever reads.
    const KEPT: usize = 20;

    fn mouse(option0: Vec<[u8; FRAME_LEN]>, option1: [u8; FRAME_LEN]) -> (HidDevice, crate::devices::hid::Sent) {
        HidDevice::fake(scripted(option0, option1, 0))
    }

    /// The same mouse, but a SET leaves its state alone.
    fn stubborn(option0: [u8; FRAME_LEN], option1: [u8; FRAME_LEN]) -> (HidDevice, crate::devices::hid::Sent) {
        HidDevice::fake(scripted(vec![option0], option1, KEPT))
    }

    fn commands(sent: &crate::devices::hid::Sent) -> Vec<u8> {
        sent.lock().unwrap().iter().map(|frame| frame[1]).collect()
    }

    fn sets(sent: &crate::devices::hid::Sent) -> usize {
        commands(sent).iter().filter(|c| [CMD_SET_OPTION0, CMD_SET_OPTION1].contains(c)).count()
    }

    #[test]
    fn the_same_value_is_not_flashed_again() {
        let (dev, sent) = mouse(vec![option0(1000)], option1(&[800, 1600], 0));
        let current = read_config(&dev, false, 0x4026).unwrap();
        write(&dev, false, 0x4026, &current, &MouseChange { polling_hz: Some(1000), dpi: Some(800), ..Default::default() }).unwrap();
        assert_eq!(sets(&sent), 0);
    }

    #[test]
    fn a_reply_that_changes_between_reads_is_not_written_back() {
        let mut torn = option0(1000);
        torn[30] ^= 0xFF;
        let (dev, sent) = mouse(vec![option0(1000), option0(1000), torn, option0(1000), torn], option1(&[800], 0));
        let current = read_config(&dev, false, 0x4026).unwrap();
        assert!(write(&dev, false, 0x4026, &current, &MouseChange { polling_hz: Some(500), ..Default::default() }).is_err());
        assert_eq!(sets(&sent), 0);
        assert_eq!(commands(&sent).iter().filter(|c| **c == CMD_GET_OPTION0).count(), 1 + 3, "asked three times, no more");
    }

    #[test]
    fn one_torn_reply_is_read_past() {
        let mut torn = option0(1000);
        torn[30] ^= 0xFF;
        let (dev, sent) = mouse(vec![option0(1000), torn, option0(1000)], option1(&[800], 0));
        let current = read_config(&dev, false, 0x4026).unwrap();
        let updated = write(&dev, false, 0x4026, &current, &MouseChange { polling_hz: Some(500), ..Default::default() }).unwrap();
        assert_eq!(updated.polling_hz, Some(500));
        let sent = sent.lock().unwrap();
        let set = sent.iter().find(|frame| frame[1] == CMD_SET_OPTION0).unwrap();
        assert!(set[25..49].iter().all(|b| *b == 0xCD), "built from the settled reply, not the torn one");
    }

    #[test]
    fn a_settled_reply_that_makes_no_sense_is_not_written_back() {
        let good = (option0(1000), option1(&[800, 1600], 0));
        let spoiled = |block: u8, at: usize, value: u8| {
            let (mut zero, mut one) = good;
            if block == 0 { zero[at] = value } else { one[at] = value }
            (zero, one)
        };
        let change = MouseChange { polling_hz: Some(500), dpi: Some(900), ..Default::default() };
        for (block, at, value, says) in [
            (0, 8, 9, "profile"),
            (0, 9, 3, "rate"),
            (1, 2, 2, "stage"),
            (1, 3, 0, "stage"),
            (1, 3, 9, "stage"),
        ] {
            let current = read_config(&mouse(vec![good.0], good.1).0, false, 0x4026).unwrap();
            let (zero, one) = spoiled(block, at, value);
            let (dev, sent) = mouse(vec![zero], one);
            let err = write(&dev, false, 0x4026, &current, &change).unwrap_err();
            assert!(err.contains(says), "{err}");
            assert_eq!(sets(&sent), 0, "neither block is sent: option {block} byte {at}");
        }
    }

    #[test]
    fn each_block_is_sent_only_for_its_own_change() {
        let change = |polling_hz, stage, dpi| MouseChange { polling_hz, stage, dpi, ..Default::default() };
        for (change, sends) in [
            (change(Some(500), None, Some(800)), vec![CMD_SET_OPTION0]),
            (change(Some(1000), None, Some(900)), vec![CMD_SET_OPTION1]),
            (change(None, Some(1), None), vec![CMD_SET_OPTION1]),
            (change(None, Some(1), Some(1600)), vec![CMD_SET_OPTION1]),
            (change(None, Some(0), None), vec![]),
            // The rate makes the mouse re-link, so nothing is sent after it.
            (change(Some(500), Some(1), Some(900)), vec![CMD_SET_OPTION1, CMD_SET_OPTION0]),
        ] {
            let (dev, sent) = mouse(vec![option0(1000)], option1(&[800, 1600], 0));
            let current = read_config(&dev, false, 0x4026).unwrap();
            let updated = write(&dev, false, 0x4026, &current, &change).unwrap();
            let sets: Vec<u8> = commands(&sent).into_iter().filter(|c| [CMD_SET_OPTION0, CMD_SET_OPTION1].contains(c)).collect();
            assert_eq!(sets, sends, "{change:?}");
            assert_eq!(updated.polling_hz, change.polling_hz.or(Some(1000)));
            let stage = change.stage.unwrap_or(0);
            assert_eq!(updated.stage, Some(stage));
            assert_eq!(updated.dpi, change.dpi.or(Some([800, 1600][usize::from(stage)])));
        }
    }

    #[test]
    fn a_mouse_that_kept_its_old_value_is_an_error() {
        // `stubborn`: the same fake, but 53/54 leave its state alone.
        let (dev, _) = stubborn(option0(1000), option1(&[800], 0));
        let current = read_config(&dev, false, 0x4026).unwrap();
        let err = write(&dev, false, 0x4026, &current, &MouseChange { polling_hz: Some(500), ..Default::default() }).unwrap_err();
        assert!(err.contains("kept"), "{err}");
    }

    #[test]
    fn the_error_names_what_the_mouse_kept() {
        for (polling_hz, stage, dpi, kept) in [
            (Some(500), None, Some(800), "the mouse kept its old report rate"),
            (None, Some(0), Some(900), "the mouse kept its old DPI"),
            (None, Some(1), None, "the mouse kept its old DPI stage"),
            (Some(500), None, Some(900), "the mouse kept its old report rate and DPI"),
        ] {
            let (dev, _) = stubborn(option0(1000), option1(&[800, 1600], 0));
            let current = read_config(&dev, false, 0x4026).unwrap();
            let change = MouseChange { polling_hz, stage, dpi, ..Default::default() };
            assert_eq!(write(&dev, false, 0x4026, &current, &change), Err(kept.into()));
        }
    }

    #[test]
    fn a_silent_mouse_is_said_to_be_silent() {
        let current = read_config(&mouse(vec![option0(1000)], option1(&[800], 0)).0, false, 0x4026).unwrap();
        let change = MouseChange { polling_hz: Some(500), ..Default::default() };
        let (dev, _) = HidDevice::fake(|_| None);
        assert_eq!(write(&dev, false, 0x4026, &current, &change), Err("the mouse did not answer".into()));
    }

    #[test]
    fn a_torn_reply_cannot_confirm_itself_through_the_receiver() {
        let mut torn = option0(1000);
        torn[30] ^= 0xFF;
        let current = read_config(&mouse(vec![option0(1000)], option1(&[800], 0)).0, false, 0x4026).unwrap();
        let change = MouseChange { polling_hz: Some(500), ..Default::default() };
        // The second answer is lost; then also the one asked for in between,
        // which leaves the receiver holding the torn reply all along.
        for between_is_lost in [false, true] {
            let (dev, sent) = relaying(scripted(vec![torn, option0(1000)], option1(&[800], 0), 0), move |command, n| {
                (command, n) == (CMD_GET_OPTION0, 2) || (between_is_lost && (command, n) == (CMD_GET_OPTION1, 1))
            });
            let written = write(&dev, true, 0x5007, &current, &change);
            assert_eq!(sets(&sent), 0);
            assert!(written.is_err());
            assert_eq!(commands(&sent).iter().filter(|c| **c == CMD_GET_OPTION0).count(), 3, "asked three times, no more");
        }
    }

    #[test]
    fn a_change_goes_through_the_receiver() {
        let (dev, sent) = relaying(scripted(vec![option0(1000)], option1(&[800, 1600], 0), 0), |_, _| false);
        let current = read_config(&dev, true, 0x5007).unwrap();
        let change = MouseChange { polling_hz: Some(4000), stage: Some(1), dpi: Some(3200), ..Default::default() };
        let updated = write(&dev, true, 0x5007, &current, &change).unwrap();
        assert_eq!((updated.polling_hz, updated.stage, updated.stages), (Some(4000), Some(1), vec![800, 3200]));
        assert_eq!(sets(&sent), 2);
    }

    #[test]
    fn only_the_bytes_that_go_back_have_to_settle() {
        // Unwritten bytes that move on every reply, as a counter would.
        for (block, at) in [(option0(1000), 18), (option1(&[800], 0), 5)] {
            let mut reply = block;
            let (dev, _) = HidDevice::fake(move |_| {
                reply[at] += 1;
                Some([&[0u8][..], &reply].concat())
            });
            assert!(settled(&dev, false, &[block[0]]).is_ok(), "{:#04x} byte {at}", block[0]);
        }
        // The checked and written ones still have to.
        for (block, at) in [(option0(1000), 8), (option0(1000), 9), (option0(1000), 60), (option1(&[800], 0), 2), (option1(&[800], 0), 3), (option1(&[800], 0), 63)] {
            let mut reply = block;
            let (dev, _) = HidDevice::fake(move |_| {
                reply[at] += 1;
                Some([&[0u8][..], &reply].concat())
            });
            assert!(settled(&dev, false, &[block[0]]).is_err(), "{:#04x} byte {at}", block[0]);
        }
    }

    #[test]
    fn an_empty_dpi_table_is_not_written_back() {
        let current = read_config(&mouse(vec![option0(1000)], option1(&[800, 1600], 0)).0, false, 0x4026).unwrap();
        let (dev, sent) = mouse(vec![option0(1000)], option1(&[0, 0], 0));
        let change = MouseChange { dpi: Some(900), ..Default::default() };
        assert!(write(&dev, false, 0x4026, &current, &change).is_err());
        assert_eq!(sets(&sent), 0);
    }

    #[test]
    fn a_switched_off_stage_is_only_chosen_with_a_dpi_for_it() {
        let (dev, sent) = mouse(vec![option0(1000)], option1(&[800, 0], 0));
        let current = read_config(&dev, false, 0x4026).unwrap();
        let change = MouseChange { stage: Some(1), ..Default::default() };
        let err = write(&dev, false, 0x4026, &current, &change).unwrap_err();
        assert!(err.contains("switched off"), "{err}");
        assert_eq!(sets(&sent), 0);
        let updated = write(&dev, false, 0x4026, &current, &MouseChange { dpi: Some(900), ..change }).unwrap();
        assert_eq!((updated.stage, updated.stages), (Some(1), vec![800, 900]));
    }

    #[test]
    fn a_dpi_for_a_stage_the_mouse_does_not_have_is_refused_whole() {
        let (dev, sent) = mouse(vec![option0(1000)], option1(&[800, 1600], 0));
        let current = read_config(&dev, false, 0x4026).unwrap();
        let change = MouseChange { polling_hz: Some(500), stage: Some(2), dpi: Some(400), ..Default::default() };
        assert_eq!(write(&dev, false, 0x4026, &current, &change), Err("no such stage".into()));
        assert_eq!(sets(&sent), 0);
    }

    #[test]
    fn one_old_answer_while_the_mouse_relinks_is_not_a_refusal() {
        let (dev, _) = HidDevice::fake(scripted(vec![option0(1000)], option1(&[800], 0), 1));
        let current = read_config(&dev, false, 0x4026).unwrap();
        let updated = write(&dev, false, 0x4026, &current, &MouseChange { polling_hz: Some(500), ..Default::default() }).unwrap();
        assert_eq!(updated.polling_hz, Some(500));
    }

    #[test]
    fn unknown_models_are_shown_but_not_changed() {
        assert!(writable(0x5007) && writable(0x5008) && writable(0x4026));
        assert!(!writable(0x40AA));
        let (dev, _) = mouse(vec![option0(1000)], option1(&[800], 0));
        let config = read_config(&dev, false, 0x40AA).unwrap();
        assert!(config.dpi_ranges.is_empty() && config.polling_choices.is_empty());
        assert_eq!((config.dpi, config.polling_hz), (Some(800), Some(1000)), "still shown");
    }

    #[test]
    fn an_empty_dpi_table_is_not_a_reading() {
        let mut reply = [0u8; FRAME_LEN];
        reply[3] = 8;
        assert_eq!(parse_option1(&reply), None);
    }

    /// Against real hardware: `cargo test ajazz_live -- --ignored --nocapture`
    /// with the mouse awake. Sends only GET commands.
    #[test]
    #[ignore]
    fn ajazz_live() {
        let found = crate::devices::hid::with_api(|api| {
            let targets: Vec<_> = api
                .device_list()
                .filter(|d| d.vendor_id() == 0x3151 && d.usage_page() == 0xFFFF && d.usage() == 2)
                .map(|d| (d.path().to_owned(), d.product_id()))
                .collect();
            targets
                .into_iter()
                .map(|(path, pid)| {
                    let via_receiver = pid != 0x4026;
                    let config = api
                        .open_path(&path).map(HidDevice::from)
                        .ok()
                        .and_then(|dev| read_config(&dev, via_receiver, pid));
                    (pid, via_receiver, config)
                })
                .collect::<Vec<_>>()
        })
        .unwrap();
        for (pid, via_receiver, config) in &found {
            println!("PID {pid:#06x} via_receiver={via_receiver}: {config:?}");
        }
        assert!(!found.is_empty(), "no 0x3151 control collection found");
    }

    /// Against real hardware, GET commands only: which bytes of the two option
    /// blocks change while nobody changes a setting. One that moves and is
    /// written back would keep `settled` from ever settling.
    /// `cargo test ajazz_live_steady -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn ajazz_live_steady() {
        let found: Vec<_> = crate::devices::hid::with_api(|api| {
            api.device_list()
                .filter(|d| d.vendor_id() == 0x3151 && d.usage_page() == 0xFFFF && d.usage() == 2)
                .map(|d| (d.path().to_owned(), d.product_id()))
                .collect()
        })
        .unwrap();
        assert!(!found.is_empty(), "no 0x3151 control collection found");
        for (path, pid) in found {
            let dev = crate::devices::hid::open(&path).unwrap();
            let via_receiver = pid != 0x4026;
            let profile = query(&dev, via_receiver, &[CMD_GET_OPTION0]).map_or(0, |reply| reply[8]);
            let mut blocks = [(vec![CMD_GET_OPTION0], Vec::new()), (vec![CMD_GET_OPTION1, profile], Vec::new())];
            for _ in 0..10 {
                for (get, replies) in &mut blocks {
                    replies.extend(query(&dev, via_receiver, get));
                }
            }
            for (get, replies) in &blocks {
                println!("PID {pid:#06x} {:#04x}: {} of 10 answered", get[0], replies.len());
                for at in 0..FRAME_LEN {
                    let values: Vec<u8> = replies.iter().map(|reply| reply[at]).collect();
                    if values.iter().any(|value| *value != values[0]) {
                        println!("  byte {at}: {values:02X?}");
                    }
                }
            }
        }
    }
}
