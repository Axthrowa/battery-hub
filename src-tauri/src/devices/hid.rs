// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Shared hidapi context + editable VID/PID table.
//!
//! IDs below were filled from this machine's diagnostic scan (2026-08-25):
//!   Logitech LIGHTSPEED receiver       VID=0x046D PID=0xC54D
//!   Logitech PRO X2 SUPERSTRIKE        VID=0x046D PID=0xC0A8  (HID++ battery)
//!   AJAZZ 2.4G 8K                       VID=0x3151 PID=0x5007
//!   soundcore Select 4 Go              (Bluetooth name match)

use super::lease::{self, Lease};
use hidapi::{BusType, DeviceInfo, HidApi, HidResult};
use std::collections::{HashMap, VecDeque};
use std::ffi::{CStr, CString};
use std::ops::Range;
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

/// How many HID exchanges a device report carries: enough for a few polls
/// of every reader, small enough to stay far under the relay's size limit.
const TRACE_LEN: usize = 400;
/// Bytes of each frame kept; every vendor frame we speak fits in 64.
const TRACE_BYTES: usize = 64;

/// One frame Battery Hub sent to or read from a device.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TraceEntry {
    /// Milliseconds since the app started.
    pub at_ms: u64,
    /// `vid:pid usagePage`, e.g. `046d:c54d ff00`.
    pub device: String,
    pub op: &'static str,
    pub data: String,
    /// `ok`, or the error hidapi gave.
    pub result: String,
}

fn trace_log() -> &'static Mutex<VecDeque<TraceEntry>> {
    static LOG: OnceLock<Mutex<VecDeque<TraceEntry>>> = OnceLock::new();
    LOG.get_or_init(|| Mutex::new(VecDeque::with_capacity(TRACE_LEN)))
}

/// Where a reply holds the device's own unit id: the interface, and the slot
/// and feature `HidDevice::hide_unit_id` was told. Not kept per handle: a late
/// reply is read by the next one.
static UNIT_IDS: Mutex<Vec<(CString, [u8; 2])>> = Mutex::new(Vec::new());

fn started() -> Instant {
    static AT: OnceLock<Instant> = OnceLock::new();
    *AT.get_or_init(Instant::now)
}

/// The latest HID exchanges, oldest first, for the device report.
pub fn trace() -> Vec<TraceEntry> {
    trace_log().lock().map(|log| log.iter().cloned().collect()).unwrap_or_default()
}

/// A HID device whose frames are recorded for the device report, so a report
/// shows what each reader asked and what came back. Everything else goes
/// straight to hidapi through `Deref`.
pub struct HidDevice {
    inner: Io,
    tag: String,
    path: CString,
    /// Declared after `inner` so the handle is closed before the next
    /// conversation starts. Only `open` takes one.
    _lease: Option<Lease>,
}

enum Io {
    Real(hidapi::HidDevice),
    #[cfg(test)]
    Fake(Fake),
}

/// Frames a fake device was sent, in order.
#[cfg(test)]
pub type Sent = std::sync::Arc<Mutex<Vec<Vec<u8>>>>;

/// What a fake device says to each frame it is sent.
#[cfg(test)]
type Answer = Box<dyn FnMut(&[u8]) -> Option<Vec<u8>> + Send>;

/// A scripted device for tests: `answer` sees every frame written or sent as a
/// feature report. A reply to a write waits as one input report; a reply to a
/// feature send stays readable until the next send.
#[cfg(test)]
struct Fake {
    answer: Mutex<Answer>,
    sent: Sent,
    input: Mutex<VecDeque<Vec<u8>>>,
    feature: Mutex<Option<Vec<u8>>>,
    /// Every frame is refused, as by a collection that does not take it.
    refuses: bool,
}

#[cfg(test)]
impl Fake {
    fn ask(&self, data: &[u8]) -> Option<Vec<u8>> {
        self.sent.lock().unwrap().push(data.to_vec());
        (self.answer.lock().unwrap())(data)
    }
}

/// Copies as much of `from` as fits, like hidapi does into the caller's buffer.
#[cfg(test)]
fn fill(buf: &mut [u8], from: &[u8]) -> usize {
    let n = buf.len().min(from.len());
    buf[..n].copy_from_slice(&from[..n]);
    n
}

/// Drops what is already queued, so that the next reply read is ours.
pub(super) fn drain(dev: &HidDevice) {
    let mut buf = [0u8; 65];
    for _ in 0..24 {
        match dev.read_timeout(&mut buf, 5) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
    }
}

impl From<hidapi::HidDevice> for HidDevice {
    fn from(inner: hidapi::HidDevice) -> Self {
        let (tag, path) = inner
            .get_device_info()
            .map(|i| (format!("{:04x}:{:04x} {:04x}", i.vendor_id(), i.product_id(), i.usage_page()), i.path().to_owned()))
            .unwrap_or_else(|_| ("?".into(), CString::default()));
        Self { inner: Io::Real(inner), tag, path, _lease: None }
    }
}

impl std::ops::Deref for HidDevice {
    type Target = hidapi::HidDevice;
    fn deref(&self) -> &hidapi::HidDevice {
        match &self.inner {
            Io::Real(real) => real,
            #[cfg(test)]
            Io::Fake(_) => unreachable!("a fake device has no hidapi handle"),
        }
    }
}

impl HidDevice {
    #[cfg(test)]
    pub fn fake(answer: impl FnMut(&[u8]) -> Option<Vec<u8>> + Send + 'static) -> (HidDevice, Sent) {
        Self::fake_at(c"fake", answer)
    }

    /// A fake on its own path, as a second receiver would be.
    #[cfg(test)]
    pub fn fake_at(path: &CStr, answer: impl FnMut(&[u8]) -> Option<Vec<u8>> + Send + 'static) -> (HidDevice, Sent) {
        let sent = Sent::default();
        let fake = Fake {
            answer: Mutex::new(Box::new(answer)),
            sent: sent.clone(),
            input: Mutex::default(),
            feature: Mutex::default(),
            refuses: false,
        };
        (HidDevice { inner: Io::Fake(fake), tag: "fake".into(), path: path.to_owned(), _lease: None }, sent)
    }

    /// A device that takes no frame at all.
    #[cfg(test)]
    pub fn refusing() -> HidDevice {
        let (mut dev, _) = HidDevice::fake(|_| None);
        if let Io::Fake(fake) = &mut dev.inner {
            fake.refuses = true;
        }
        dev
    }

    /// Where this interface was opened. Two devices of one model differ here
    /// and nowhere else.
    pub fn path(&self) -> &CStr {
        &self.path
    }

    /// `data` as the trace keeps it: what identifies this one device is zeros.
    pub(super) fn traced(&self, data: &[u8]) -> String {
        let own = self.own_bytes(data);
        data.iter()
            .take(TRACE_BYTES)
            .enumerate()
            .map(|(at, b)| format!("{:02X}", if own.contains(&at) { 0 } else { *b }))
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Which bytes of a frame identify this one device.
    fn own_bytes(&self, data: &[u8]) -> Range<usize> {
        // A Sony controller's pairing report: its Bluetooth address and the PC's.
        if data.first() == Some(&0x09) && self.tag.starts_with("054c:") {
            return 1..TRACE_BYTES;
        }
        // The same three layouts `read_answer_as` takes.
        let head = match data {
            [0x10..=0x12, ..] => 1,
            [0, 0x10..=0x12, ..] => 2,
            _ => 0,
        };
        let Some(&[index, feature, call]) = data.get(head..head + 3) else {
            return 0..0;
        };
        let known = UNIT_IDS.lock().unwrap_or_else(|e| e.into_inner());
        if call >> 4 == 0 && known.iter().any(|(path, at)| *path == self.path && *at == [index, feature]) {
            // Behind the three header bytes and the entity count.
            head + 4..head + 8
        } else {
            0..0
        }
    }

    fn record<T>(&self, op: &'static str, data: &[u8], result: &HidResult<T>) {
        let entry = TraceEntry {
            at_ms: started().elapsed().as_millis() as u64,
            device: self.tag.clone(),
            op,
            data: self.traced(data),
            result: match result {
                Ok(_) => "ok".into(),
                Err(e) => e.to_string(),
            },
        };
        if let Ok(mut log) = trace_log().lock() {
            if log.len() == TRACE_LEN {
                log.pop_front();
            }
            log.push_back(entry);
        }
    }

    /// The reply to function 0 of HID++ feature `feature` on slot `index` of this
    /// interface carries the device's own unit id: the trace gets zeros for it.
    pub fn hide_unit_id(&self, index: u8, feature: u8) {
        let entry = (self.path.clone(), [index, feature]);
        let mut known = UNIT_IDS.lock().unwrap_or_else(|e| e.into_inner());
        if !known.contains(&entry) {
            known.push(entry);
        }
    }

    pub fn write(&self, data: &[u8]) -> HidResult<usize> {
        let result = match &self.inner {
            Io::Real(real) => real.write(data),
            #[cfg(test)]
            Io::Fake(fake) if fake.refuses => Err(hidapi::HidError::HidApiErrorEmpty),
            #[cfg(test)]
            Io::Fake(fake) => {
                if let Some(reply) = fake.ask(data) {
                    fake.input.lock().unwrap().push_back(reply);
                }
                Ok(data.len())
            }
        };
        self.record("write", data, &result);
        result
    }

    pub fn send_feature_report(&self, data: &[u8]) -> HidResult<()> {
        let result = match &self.inner {
            Io::Real(real) => real.send_feature_report(data),
            #[cfg(test)]
            Io::Fake(fake) if fake.refuses => Err(hidapi::HidError::HidApiErrorEmpty),
            #[cfg(test)]
            Io::Fake(fake) => {
                *fake.feature.lock().unwrap() = fake.ask(data);
                Ok(())
            }
        };
        self.record("setFeature", data, &result);
        result
    }

    pub fn get_feature_report(&self, buf: &mut [u8]) -> HidResult<usize> {
        let result = match &self.inner {
            Io::Real(real) => real.get_feature_report(buf),
            #[cfg(test)]
            Io::Fake(fake) => Ok(fake.feature.lock().unwrap().as_deref().map_or(0, |reply| fill(buf, reply))),
        };
        let n = *result.as_ref().unwrap_or(&0);
        self.record("getFeature", buf.get(..n).unwrap_or(buf), &result);
        result
    }

    pub fn read_timeout(&self, buf: &mut [u8], timeout: i32) -> HidResult<usize> {
        let result = match &self.inner {
            Io::Real(real) => real.read_timeout(buf, timeout),
            #[cfg(test)]
            Io::Fake(fake) => {
                let next = fake.input.lock().unwrap().pop_front();
                match next {
                    Some(report) => Ok(fill(buf, &report)),
                    None => {
                        std::thread::sleep(Duration::from_millis(1));
                        Ok(0)
                    }
                }
            }
        };
        self.record_read(buf, &result);
        result
    }

    /// Empty reads are timeouts while waiting for a reply; recording them
    /// would push the frames that matter out of the log.
    fn record_read(&self, buf: &[u8], result: &HidResult<usize>) {
        match result {
            Ok(0) => {}
            Ok(n) => self.record("read", buf.get(..*n).unwrap_or(buf), result),
            Err(_) => self.record("read", &[], result),
        }
    }
}

// ---------------------------------------------------------------------------
// RAZER — BlackShark V2 HyperSpeed (dongle + optional wired)
// ---------------------------------------------------------------------------
pub const RAZER_VID: u16 = 0x1532;
pub const RAZER_PID_DONGLE: u16 = 0x0565;
pub const RAZER_PID_WIRED: u16 = 0x056E;

// ---------------------------------------------------------------------------
// LOGITECH — Unifying / Lightspeed / Bolt USB receiver (HID++)
// ---------------------------------------------------------------------------
// BURAYA LOGITECH VID GİRİLECEK: 0x046D
pub const LOGITECH_VID: u16 = 0x046D;

// None = scan receivers + direct HID++ peripherals (needed for accurate %).
// Some(pid) = only that PID (debug). This PC: receiver 0xC54D + mouse 0xC0A8.
pub const LOGITECH_PID_OVERRIDE: Option<u16> = None;

// ---------------------------------------------------------------------------
// AJAZZ — 2.4 GHz OEM receivers (Usage Page 0xFF00 / 0xFFFF / Battery 0x85)
// ---------------------------------------------------------------------------

pub const AJAZZ_VID: u16 = 0x3151;
pub const AJAZZ_VIDS: &[u16] = &[
    AJAZZ_VID, // AJAZZ 2.4G 8K (this machine)
    // 0x3554 and 0x258A were here until the Aula reader was written. Both are
    // Compx, and this reader probes by writing 0xF7 frames to every candidate
    // it can reach: aimed at an Aula receiver those frames leave its own
    // request/response channel unable to answer, so the keyboard reads as
    // silent while a mouse two entries up is reporting fine.
    // 0x093A, 0x18F8 and 0x1A2C went the same way: shared OEM ids, not Ajazz
    // ones. 0x1A2C is still covered, through the Aula list.
];

// ---------------------------------------------------------------------------
// SOUNDCORE — Bluetooth friendly-name filter
// ---------------------------------------------------------------------------
pub const SOUNDCORE_NAME_HINTS: &[&str] = &[
    "soundcore",
    "select 4 go",
    "select go",
    "anker life",
    "anker sound",
    "anker",
];

/// Strings a receiver puts in its USB descriptor. A 2.4 GHz dongle is an
/// ordinary USB device to Windows, so the bus alone cannot separate it from a
/// cable — only the receiver's own name can.
const RECEIVER_HINTS: &[&str] = &[
    "2.4g",
    "2.4 g",
    "2.4ghz",
    "2.4 ghz",
    "receiver",
    "dongle",
    "lightspeed",
    "hyperspeed",
    "unifying",
    "logi bolt",
];

fn wireless_usb_label(name: &str) -> Option<&'static str> {
    let name = name.to_ascii_lowercase();
    if RECEIVER_HINTS.iter().any(|hint| name.contains(hint)) {
        Some("2.4 GHz")
    } else if name.contains("wireless") {
        // The product advertises wireless capability, but a direct USB HID
        // interface does not prove which radio or whether it is on a cable.
        Some("Wireless USB")
    } else {
        None
    }
}

/// What to show as the link for a device the generic readers picked up.
///
/// Bluetooth is decided by the bus (Windows reports it through the compatible
/// IDs); everything else is USB-rooted, where a receiver is recognised by name
/// and anything unrecognised keeps the old neutral label.
pub fn transport_label(info: &DeviceInfo) -> &'static str {
    if matches!(info.bus_type(), BusType::Bluetooth) {
        return "Bluetooth";
    }
    let name = format!(
        "{} {}",
        info.manufacturer_string().unwrap_or_default(),
        info.product_string().unwrap_or_default()
    );
    wireless_usb_label(&name).unwrap_or("HID")
}

/// Vendors a dedicated reader already speaks for.
///
/// Their hardware needs no teaching, and offering it anyway is actively
/// harmful: the scan can only propose bytes that hold still, and on a keyboard
/// whose charge lives behind a request/response frame the steady bytes are
/// firmware constants. Someone picks the one nearest the real percentage and
/// the app reports that number for good.
pub fn covered_by_a_reader(vendor_id: u16) -> bool {
    vendor_id == RAZER_VID
        || vendor_id == LOGITECH_VID
        || vendor_id == super::steelseries::STEELSERIES_VID
        || AJAZZ_VIDS.contains(&vendor_id)
        || super::aula::AULA_VIDS.contains(&vendor_id)
}

fn hid_context() -> &'static Mutex<Option<HidApi>> {
    static CONTEXT: OnceLock<Mutex<Option<HidApi>>> = OnceLock::new();
    CONTEXT.get_or_init(|| Mutex::new(None))
}

/// Enumerating every HID interface means opening every one of them, and the
/// readers run eight deep behind this lock: doing it per reader put the same
/// hardware through it eight times a poll, which cost seconds and left 2.4 GHz
/// receivers too busy to answer their own vendor frames. One sweep is enough
/// for a whole round of readers.
const ENUMERATION_TTL: Duration = Duration::from_secs(2);

fn last_enumeration() -> &'static Mutex<Option<Instant>> {
    static AT: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();
    AT.get_or_init(|| Mutex::new(None))
}

pub fn with_api<T>(f: impl FnOnce(&HidApi) -> T) -> Result<T, String> {
    let mut guard = hid_context()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    if guard.is_none() {
        match HidApi::new() {
            Ok(api) => *guard = Some(api),
            Err(e) => return Err(format!("HID init failed: {e}")),
        }
    }
    let Some(api) = guard.as_mut() else {
        return Err("HID init failed".into());
    };

    let stale = last_enumeration()
        .lock()
        .map(|at| at.is_none_or(|at| at.elapsed() >= ENUMERATION_TTL))
        .unwrap_or(true);
    if stale {
        if let Err(e) = refresh_device_list(api) {
            return Err(format!("HID enumeration failed: {e}"));
        }
        if let Ok(mut at) = last_enumeration().lock() {
            *at = Some(Instant::now());
        }
    }
    Ok(f(api))
}

/// The listed interfaces that match, copied out so the lock is let go at
/// once. Talking to a device happens after, through `open`: a reader that
/// kept the lock through its timeouts made every other reader wait, which is
/// how one slow receiver turned each poll into ten seconds.
pub fn infos(filter: impl Fn(&DeviceInfo) -> bool) -> Vec<DeviceInfo> {
    with_api(|api| api.device_list().filter(|info| filter(info)).cloned().collect()).unwrap_or_default()
}

/// What `open` answers when another thread kept the device for the whole wait.
/// Every collection shares the lease, so trying the next one only waits again.
pub const BUSY: &str = "the device is busy with another request";

/// What `open` answers for a vendor that is being left alone (see `pause`).
pub const PAUSED: &str = "a firmware update is running";

/// What a vendor's pause was before `Pauses::pause`, for `Pauses::restore`.
pub struct Earlier {
    /// Its limit, when it was live.
    until: Option<Instant>,
    /// The limit that took its place.
    replaced_by: Instant,
    /// The updates now waited for, and what was known of each.
    updates: Vec<(String, Option<bool>)>,
}

/// Vendors that are left alone while their own app flashes a device. A frame
/// from here could disturb that, and a disturbed flash can leave the device
/// unusable. The whole vendor, since a device and its receiver change their
/// product ids on the way.
#[derive(Default)]
struct Pauses {
    until: HashMap<u16, Instant>,
    /// The updates each pause waits for, by the app's own id of the device,
    /// and whether each was seen running since the pause began.
    updates: HashMap<(u16, String), bool>,
}

impl Pauses {
    fn live(&self, vendor_id: u16, now: Instant) -> bool {
        self.until.get(&vendor_id).is_some_and(|until| now < *until)
    }

    fn pause(&mut self, vendor_id: u16, updates: &[String], for_: Duration, now: Instant) -> Earlier {
        if !self.live(vendor_id, now) {
            // What a pause that ran out was waiting for is no news any more.
            self.resume(vendor_id);
        }
        let replaced_by = now + for_;
        Earlier {
            until: self.until.insert(vendor_id, replaced_by),
            replaced_by,
            updates: updates
                .iter()
                .map(|id| (id.clone(), self.updates.insert((vendor_id, id.clone()), false)))
                .collect(),
        }
    }

    /// Take back a `pause` whose updates did not start. What was seen of any
    /// update since then stays.
    fn restore(&mut self, vendor_id: u16, earlier: Earlier) {
        for (id, before) in earlier.updates {
            let key = (vendor_id, id);
            if self.updates.get(&key) == Some(&false) {
                match before {
                    Some(seen) => self.updates.insert(key, seen),
                    None => self.updates.remove(&key),
                };
            }
        }
        if !self.updates.keys().any(|(vendor, _)| *vendor == vendor_id) {
            self.resume(vendor_id);
        } else if let Some(until) = earlier.until.filter(|_| self.until.get(&vendor_id) == Some(&earlier.replaced_by)) {
            self.until.insert(vendor_id, until);
        }
    }

    fn resume(&mut self, vendor_id: u16) {
        self.until.remove(&vendor_id);
        self.updates.retain(|(vendor, _), _| *vendor != vendor_id);
    }

    fn follow(&mut self, vendor_id: u16, update: &str, running: bool, for_: Duration, now: Instant) {
        let key = (vendor_id, update.to_string());
        if running {
            self.pause(vendor_id, &[], for_, now);
            self.updates.insert(key, true);
        } else if self.updates.get(&key) == Some(&true) {
            self.updates.remove(&key);
            if !self.updates.keys().any(|(vendor, _)| *vendor == vendor_id) {
                self.resume(vendor_id);
            }
        }
    }
}

fn pauses() -> MutexGuard<'static, Pauses> {
    static PAUSES: OnceLock<Mutex<Pauses>> = OnceLock::new();
    PAUSES.get_or_init(Mutex::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether the device with this lease key belongs to a vendor left alone now.
fn paused(key: &str, until: &HashMap<u16, Instant>, now: Instant) -> bool {
    lease::vendor(key).and_then(|vendor| until.get(&vendor)).is_some_and(|until| now < *until)
}

/// Open no device of this vendor until `updates` have run and ended (see
/// `follow_update`), and for `for_` at most. A conversation that is already
/// running goes on: `lease::wait_until_idle` waits for its end. When the
/// updates do not start after all, give the answer to `restore_pause`.
pub fn pause(vendor_id: u16, updates: &[String], for_: Duration) -> Earlier {
    pauses().pause(vendor_id, updates, for_, Instant::now())
}

/// Leave the vendor's pause as it was before `pause`, also when there was none.
pub fn restore_pause(vendor_id: u16, earlier: Earlier) {
    pauses().restore(vendor_id, earlier);
}

/// Note whether the vendor's app says this update runs. One that nobody here
/// started begins a pause, and each time it is seen running the pause lasts
/// `for_` from then. The pause ends when every update it waits for was
/// seen running and then not: right after the start the app may still say the
/// update is only ready.
pub fn follow_update(vendor_id: u16, update: &str, running: bool, for_: Duration) {
    pauses().follow(vendor_id, update, running, for_, Instant::now());
}

pub fn vendor_paused(vendor_id: u16) -> bool {
    pauses().live(vendor_id, Instant::now())
}

/// Whether the device behind this path is to be left alone now. `open` asks by
/// itself; this is for what reaches a device another way.
pub fn is_paused(path: &CStr) -> bool {
    paused(&lease::key(&path.to_string_lossy()), &pauses().until, Instant::now())
}

/// The same for a Bluetooth device by its `bluetooth:<address>` id. The id
/// names no vendor, but the HID path of the same device has both. Looked up in
/// the list as it is: listing anew asks every device for its name.
pub fn is_bluetooth_paused(device_id: &str) -> bool {
    let context = hid_context().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    context.as_ref().is_some_and(|api| {
        api.device_list().any(|info| has_address(&info.path().to_string_lossy(), device_id) && is_paused(info.path()))
    })
}

fn has_address(path: &str, device_id: &str) -> bool {
    device_id.strip_prefix("bluetooth:").is_some_and(|address| path.to_ascii_lowercase().contains(address))
}

/// Open one interface by path. Opening needs no fresh enumeration and holds
/// the shared context only for the open call itself.
///
/// The device is leased until the returned handle is dropped. The lease comes
/// before the context, so never call this inside `with_api`, nor while the same
/// thread still holds a handle to another interface of the device.
pub fn open(path: &CStr) -> Result<HidDevice, String> {
    open_within(path, lease::WAIT)
}

fn open_within(path: &CStr, wait: Duration) -> Result<HidDevice, String> {
    if is_paused(path) {
        return Err(PAUSED.into());
    }
    let lease = lease::acquire(lease::key(&path.to_string_lossy()), wait).ok_or(BUSY)?;
    // The pause may have begun while this waited in line.
    if is_paused(path) {
        return Err(PAUSED.into());
    }
    let mut guard = hid_context()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if guard.is_none() {
        *guard = Some(HidApi::new().map_err(|e| format!("HID init failed: {e}"))?);
    }
    let api = guard.as_ref().ok_or("HID init failed")?;
    let dev = api.open_path(path).map_err(|e| e.to_string())?;
    Ok(HidDevice { path: path.to_owned(), _lease: Some(lease), ..HidDevice::from(dev) })
}

fn refresh_device_list(api: &mut HidApi) -> HidResult<()> {
    // Enumerate all HID devices so any brand with a battery page / vendor
    // interface can be discovered (specialized readers still filter by VID).
    api.reset_devices()?;
    api.add_devices(0, 0)?;
    Ok(())
}

#[cfg(test)]
mod transport_tests {
    use super::wireless_usb_label;

    #[test]
    fn explicit_radio_or_wireless_names_are_discovered_without_a_brand_table() {
        assert_eq!(wireless_usb_label("LIGHTSPEED Receiver"), Some("2.4 GHz"));
        assert_eq!(wireless_usb_label("2.4GHz Mouse"), Some("2.4 GHz"));
        assert_eq!(
            wireless_usb_label("Acme Wireless Mouse"),
            Some("Wireless USB")
        );
        assert_eq!(wireless_usb_label("USB Gaming Mouse"), None);
        assert_eq!(wireless_usb_label("USB Input Device"), None);
    }
}

#[cfg(test)]
mod trace_tests {
    use super::*;

    #[test]
    fn a_unit_id_is_zeros_in_the_trace_only() {
        let (mut dev, _) = HidDevice::fake(|_| None);
        dev.path = c"trace-unit-id".into();
        let hexed = |data: &[u8]| data.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" ");
        // Report id, slot, feature, call; then entity count, unit id, transport, model id.
        let reply = [0x11, 1, 4, 0x0B, 3, 0xA1, 0xB2, 0xC3, 0xD4, 0, 6, 0x40, 0x99];
        let kept = [0x11, 1, 4, 0x0B, 3, 0, 0, 0, 0, 0, 6, 0x40, 0x99];
        assert_eq!(dev.traced(&reply), hexed(&reply), "nothing is known about feature 4 yet");
        dev.hide_unit_id(1, 4);
        assert_eq!(dev.traced(&reply), hexed(&kept));
        // The two other layouts `read_answer_as` takes: no report id, and a zero before it.
        assert_eq!(dev.traced(&reply[1..]), hexed(&kept[1..]));
        assert_eq!(dev.traced(&[&[0], &reply[..]].concat()), hexed(&[&[0], &kept[..]].concat()));
        // A reply can come after the handle that asked for it is gone.
        let (mut later, _) = HidDevice::fake(|_| None);
        later.path = c"trace-unit-id".into();
        assert_eq!(later.traced(&reply), hexed(&kept));

        for other in [
            [0x11, 1, 4, 0x1B, 0, 0xA1, 0xB2, 0xC3, 0xD4], // another function
            [0x11, 1, 5, 0x0B, 0, 0xA1, 0xB2, 0xC3, 0xD4], // another feature
            [0x11, 2, 4, 0x0B, 0, 0xA1, 0xB2, 0xC3, 0xD4], // another slot
        ] {
            assert_eq!(dev.traced(&other), hexed(&other));
        }
    }

    #[test]
    fn a_controllers_pairing_report_is_zeros_in_the_trace() {
        let (mut dev, _) = HidDevice::fake(|_| None);
        let pairing = [0x09, 0xA1, 0xB2, 0xC3];
        assert_eq!(dev.traced(&pairing), "09 A1 B2 C3");
        dev.tag = "054c:0ce6 0001".into();
        assert_eq!(dev.traced(&pairing), "09 00 00 00");
        assert_eq!(dev.traced(&[0x01, 0xA1]), "01 A1");
    }
}

#[cfg(test)]
mod open_tests {
    use super::*;

    #[test]
    fn a_leased_device_is_not_opened_again() {
        let _held = lease::acquire(lease::key(r"\\?\hid#test-open&mi_00#1#{guid}"), Duration::from_secs(1)).unwrap();
        let sibling = cr"\\?\hid#test-open&mi_01#2#{guid}";
        assert_eq!(open_within(sibling, Duration::from_millis(10)).err().as_deref(), Some(BUSY));
    }

    // Each test that pauses for real has a vendor id of its own: the pauses
    // are shared with every test running beside it.
    #[test]
    fn a_paused_vendor_is_not_opened_and_leaves_no_lease_behind() {
        let path = cr"\\?\hid#vid_fe11&pid_0001&mi_00#1#{guid}";
        let earlier = pause(0xFE11, &["dev1".into()], Duration::from_secs(60));
        assert_eq!(open(path).err().as_deref(), Some(PAUSED));
        assert!(is_paused(path) && vendor_paused(0xFE11) && !vendor_paused(0xFE12));
        assert!(lease::wait_until_idle(0xFE11, Duration::ZERO));
        restore_pause(0xFE11, earlier);
        assert!(!is_paused(path));
    }

    #[test]
    fn a_reader_already_in_line_does_not_open_once_the_pause_began() {
        let path = cr"\\?\hid#vid_fe13&pid_0001&mi_00#1#{guid}";
        let held = lease::acquire(lease::key(&path.to_string_lossy()), Duration::from_secs(1)).unwrap();
        let waiter = std::thread::spawn(move || open_within(path, Duration::from_secs(5)).err());
        std::thread::sleep(Duration::from_millis(50));
        pause(0xFE13, &["dev1".into()], Duration::from_secs(60));
        drop(held);
        assert_eq!(waiter.join().unwrap().as_deref(), Some(PAUSED));
        assert!(lease::wait_until_idle(0xFE13, Duration::ZERO), "it left the line");
    }
}

#[cfg(test)]
mod pause_tests {
    use super::*;

    const LIMIT: Duration = Duration::from_secs(600);

    fn started(updates: &[&str], now: Instant) -> Pauses {
        let mut pauses = Pauses::default();
        let updates: Vec<String> = updates.iter().map(|id| id.to_string()).collect();
        pauses.pause(LOGITECH_VID, &updates, LIMIT, now);
        pauses
    }

    #[test]
    fn a_flashing_vendor_is_left_alone_until_its_time_is_up() {
        let now = Instant::now();
        let until = HashMap::from([(0x046D, now + Duration::from_secs(600))]);
        assert!(paused("vid_046d&pid_c54d", &until, now));
        assert!(!paused("vid_1532&pid_007d", &until, now));
        assert!(!paused("vid_046d&pid_c54d", &until, now + Duration::from_secs(601)));
        // Over Bluetooth the same vendor is written another way.
        assert!(paused("{00001812-0000-1000-8000-00805f9b34fb}_dev_vid&02046d_pid&b034_rev&0007_aa01", &until, now));
        assert!(!paused("odd path", &until, now));
    }

    #[test]
    fn a_bluetooth_device_is_found_by_the_address_in_its_hid_path() {
        let path = r"\\?\HID#{00001812}_Dev_VID&02046D_PID&B034_REV&0007_D1B2C3D4E5F6&Col02#9&1#{guid}";
        assert!(has_address(path, "bluetooth:d1b2c3d4e5f6"));
        assert!(!has_address(path, "bluetooth:d1b2c3d4e5f7"));
        assert!(!has_address(path, "BluetoothLE#endpoint"), "an id without an address");
    }

    #[test]
    fn only_an_update_seen_running_can_end_the_pause() {
        let now = Instant::now();
        let mut pauses = started(&["dev1"], now);
        let mut follow = |running| {
            pauses.follow(LOGITECH_VID, "dev1", running, LIMIT, now);
            pauses.live(LOGITECH_VID, now)
        };
        assert!(follow(false), "G HUB still says ready right after the start");
        assert!(follow(true));
        assert!(!follow(false), "it ran, and runs no more");
    }

    #[test]
    fn a_new_pause_does_not_remember_the_last_one() {
        let now = Instant::now();
        let mut pauses = started(&["dev1"], now);
        pauses.follow(LOGITECH_VID, "dev1", true, LIMIT, now);
        // The window was closed, and nobody saw the end of it.
        let later = now + LIMIT * 2;
        assert!(!pauses.live(LOGITECH_VID, later));
        pauses.pause(LOGITECH_VID, &["dev1".into()], LIMIT, later);
        pauses.follow(LOGITECH_VID, "dev1", false, LIMIT, later);
        assert!(pauses.live(LOGITECH_VID, later));
    }

    #[test]
    fn another_device_does_not_end_the_pause() {
        let now = Instant::now();
        let mut pauses = started(&["dev1", "receiver"], now);
        pauses.follow(LOGITECH_VID, "dev1", true, LIMIT, now);
        pauses.follow(LOGITECH_VID, "dev2", false, LIMIT, now);
        assert!(pauses.live(LOGITECH_VID, now));
        // One that G HUB flashes on the side ends, the awaited ones have not.
        pauses.follow(LOGITECH_VID, "dev2", true, LIMIT, now);
        pauses.follow(LOGITECH_VID, "dev2", false, LIMIT, now);
        assert!(pauses.live(LOGITECH_VID, now));
        pauses.follow(LOGITECH_VID, "dev1", false, LIMIT, now);
        assert!(pauses.live(LOGITECH_VID, now), "the receiver is flashed with it and is not done");
        pauses.follow(LOGITECH_VID, "receiver", true, LIMIT, now);
        pauses.follow(LOGITECH_VID, "receiver", false, LIMIT, now);
        assert!(!pauses.live(LOGITECH_VID, now));
    }

    #[test]
    fn an_update_started_elsewhere_begins_a_pause() {
        let now = Instant::now();
        let mut pauses = Pauses::default();
        pauses.follow(LOGITECH_VID, "dev1", false, LIMIT, now);
        assert!(!pauses.live(LOGITECH_VID, now));
        pauses.follow(LOGITECH_VID, "dev1", true, LIMIT, now);
        assert!(pauses.live(LOGITECH_VID, now));
        pauses.follow(LOGITECH_VID, "dev1", true, LIMIT, now + LIMIT / 2);
        assert!(pauses.live(LOGITECH_VID, now + LIMIT), "the limit counts from when it was last seen running");
        assert!(!pauses.live(LOGITECH_VID, now + LIMIT / 2 + LIMIT));
        pauses.follow(LOGITECH_VID, "dev1", false, LIMIT, now + LIMIT);
        assert!(!pauses.live(LOGITECH_VID, now + LIMIT));
    }

    #[test]
    fn a_start_that_did_not_happen_leaves_the_earlier_pause_as_it_was() {
        let now = Instant::now();
        let later = now + LIMIT / 2;
        let mut pauses = started(&["dev1", "dev2"], now);
        pauses.follow(LOGITECH_VID, "dev1", true, LIMIT, now);
        let (until, updates) = (pauses.until.clone(), pauses.updates.clone());
        let earlier = pauses.pause(LOGITECH_VID, &["dev1".into(), "dev3".into()], LIMIT, later);
        pauses.restore(LOGITECH_VID, earlier);
        assert_eq!((&pauses.until, &pauses.updates), (&until, &updates));

        // What was learned while the start was being tried is kept.
        let earlier = pauses.pause(LOGITECH_VID, &["dev3".into()], LIMIT, later);
        pauses.follow(LOGITECH_VID, "dev3", true, LIMIT, later + Duration::from_secs(1));
        pauses.restore(LOGITECH_VID, earlier);
        assert!(pauses.live(LOGITECH_VID, now + LIMIT), "it runs after all");

        let mut pauses = started(&["dev1"], now);
        pauses.follow(LOGITECH_VID, "dev1", true, LIMIT, now);
        let earlier = pauses.pause(LOGITECH_VID, &["dev3".into()], LIMIT, later);
        pauses.follow(LOGITECH_VID, "dev1", false, LIMIT, later);
        pauses.restore(LOGITECH_VID, earlier);
        assert!(!pauses.live(LOGITECH_VID, later), "the update it waited for ended meanwhile");
    }
}

#[cfg(test)]
mod fake_tests {
    use super::HidDevice;

    #[test]
    fn a_fake_device_records_what_is_sent_and_replays_answers() {
        let (dev, sent) = HidDevice::fake(|frame| (frame[0] == 0x10).then(|| vec![0x11, 0x22]));
        let mut buf = [0u8; 8];
        assert_eq!(dev.read_timeout(&mut buf, 1).unwrap(), 0, "nothing asked yet");
        dev.write(&[0x10, 0x01]).unwrap();
        assert_eq!(dev.read_timeout(&mut buf, 1).unwrap(), 2);
        assert_eq!(&buf[..2], &[0x11, 0x22]);
        assert_eq!(dev.read_timeout(&mut buf, 1).unwrap(), 0, "an input report is read once");
        dev.send_feature_report(&[0x10]).unwrap();
        assert_eq!(dev.get_feature_report(&mut buf).unwrap(), 2);
        assert_eq!(dev.get_feature_report(&mut buf).unwrap(), 2, "a feature reply stays until the next send");
        assert_eq!(*sent.lock().unwrap(), vec![vec![0x10, 0x01], vec![0x10]]);
    }
}
