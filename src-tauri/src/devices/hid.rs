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
use std::collections::VecDeque;
use std::ffi::{CStr, CString};
use std::sync::{Mutex, OnceLock};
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
        let sent = Sent::default();
        let fake = Fake {
            answer: Mutex::new(Box::new(answer)),
            sent: sent.clone(),
            input: Mutex::default(),
            feature: Mutex::default(),
        };
        (HidDevice { inner: Io::Fake(fake), tag: "fake".into(), path: c"fake".into(), _lease: None }, sent)
    }

    /// Where this interface was opened. Two devices of one model differ here
    /// and nowhere else.
    pub fn path(&self) -> &CStr {
        &self.path
    }

    fn record<T>(&self, op: &'static str, data: &[u8], result: &HidResult<T>) {
        let entry = TraceEntry {
            at_ms: started().elapsed().as_millis() as u64,
            device: self.tag.clone(),
            op,
            data: data.iter().take(TRACE_BYTES).map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" "),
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

    pub fn write(&self, data: &[u8]) -> HidResult<usize> {
        let result = match &self.inner {
            Io::Real(real) => real.write(data),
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
    let lease = lease::acquire(lease::key(&path.to_string_lossy()), wait).ok_or(BUSY)?;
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
mod open_tests {
    use super::*;

    #[test]
    fn a_leased_device_is_not_opened_again() {
        let _held = lease::acquire(lease::key(r"\\?\hid#test-open&mi_00#1#{guid}"), Duration::from_secs(1)).unwrap();
        let sibling = cr"\\?\hid#test-open&mi_01#2#{guid}";
        assert_eq!(open_within(sibling, Duration::from_millis(10)).err().as_deref(), Some(BUSY));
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
