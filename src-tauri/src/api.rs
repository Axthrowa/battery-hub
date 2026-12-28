// Copyright (c) 2026 AxthrowA. All rights reserved.
//! The local API: battery levels for Stream Deck, Rainmeter, OBS, Home
//! Assistant and the like, served by the tray process on `127.0.0.1` only.
//!
//! Off by default. `GET /devices` answers the current state as JSON and
//! `WS /events` pushes the same JSON whenever it changes. The JSON is a
//! public, versioned shape (`schema`), kept apart from the app's internal
//! `DeviceReading` so that internal changes do not break anyone's widget.
//!
//! What keeps it local:
//! - It binds `127.0.0.1` only, never `0.0.0.0`.
//! - The `Host` header must name the loopback address and port, which stops a
//!   web page from reaching it through DNS rebinding.
//! - A browser request from another site (`Origin` header) is refused unless
//!   it carries the token, so a page cannot open the WebSocket either. Only
//!   token holders get CORS headers.
//! - An optional token (`Authorization: Bearer …` or `?token=…`) is required
//!   for everything once set.
//! - Request heads are capped in size, and connections in number and time.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Serialize;

use crate::devices::{DeviceKind, DeviceReading, DeviceSnapshot};
use crate::notify::default_low_threshold;
use crate::public_id::{mask_addresses, public_key_of};
use crate::{devices, LockExt};

pub(crate) const DEFAULT_PORT: u16 = 47821;
const SCHEMA: u32 = 1;
const MAX_HEAD_BYTES: usize = 8 * 1024;
const MAX_CONNECTIONS: usize = 16;
/// A client that sends or takes nothing for this long is dropped.
const IO_TIMEOUT: Duration = Duration::from_secs(5);
/// A quiet socket is pinged this often, so a client that
/// left gives its place back: what it sent is only read after a send.
const PING_EVERY: Duration = Duration::from_secs(5);

// --- the public shape --------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PublicDevice {
    /// Stable for the device across polls, restarts and cable/dongle moves
    /// (see `public_id`).
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) brand: String,
    pub(crate) kind: DeviceKind,
    /// Answering now. A present but unreadable device is listed with
    /// `connected: true` and `percent: null`; never with a made-up level.
    pub(crate) connected: bool,
    pub(crate) percent: Option<u8>,
    pub(crate) charging: bool,
    pub(crate) full: bool,
    /// Below its warning level, the same test the toast uses. Never set by a
    /// level Battery Hub doubts (see `confidence`).
    pub(crate) low: bool,
    pub(crate) low_threshold: u8,
    /// An estimate from the device's own measured use; absent until that
    /// supports one, and while it charges.
    pub(crate) estimated_minutes_left: Option<u32>,
    pub(crate) transport: String,
    /// The firmware version, where the vendor protocol reports one.
    pub(crate) firmware: Option<String>,
    /// 0-100, how far `percent` can be believed; below 50 it is doubtful.
    pub(crate) confidence: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PublicState {
    pub(crate) schema: u32,
    pub(crate) app: &'static str,
    pub(crate) version: &'static str,
    /// Unix milliseconds of the reading.
    pub(crate) updated_at: u64,
    /// Lowest level among devices that report one.
    pub(crate) lowest: Option<u8>,
    pub(crate) devices: Vec<PublicDevice>,
}

const HOUR_MS: f64 = 3_600_000.0;
/// Faster than this is a misread (a level jumping on reconnect), not use.
const MAX_POINTS_PER_HOUR: f64 = 60.0;

fn drain_rate(consumed: Option<u32>, active_ms: Option<u64>, min_points: u32, min_ms: u64) -> Option<f64> {
    let (consumed, active_ms) = (consumed?, active_ms?);
    if consumed < min_points || active_ms < min_ms {
        return None;
    }
    let rate = f64::from(consumed) / active_ms as f64;
    (rate * HOUR_MS <= MAX_POINTS_PER_HOUR && rate > 0.0).then_some(rate)
}

/// Minutes the current level should last in use, by the same rule as the
/// dashboard (`remainingEstimate` in src/lib/chargeStats.ts): this charge's
/// rate once it has used 5 points over 30 minutes, else the recent drain
/// (3 points, 20 minutes), else the last full cycle — and nothing otherwise.
pub(crate) fn estimated_minutes_left(device: &DeviceReading) -> Option<u32> {
    let left = device.percent.filter(|p| *p > 0)?;
    if !device.ok || device.charging {
        return None;
    }
    let rate = drain_rate(device.consumed_percent.map(u32::from), device.battery_active_ms, 5, 30 * 60_000)
        .or_else(|| drain_rate(device.drain_points, device.drain_ms, 3, 20 * 60_000))
        .or_else(|| {
            drain_rate(
                device.previous_consumed_percent.map(u32::from),
                device.previous_battery_active_ms,
                5,
                30 * 60_000,
            )
        })?;
    Some((f64::from(left) / rate / 60_000.0).round() as u32)
}

/// Minutes the current level should last with the mouse at `hz`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RateEstimate {
    pub(crate) minutes: u32,
    /// Learned at another rate (the nearest one) or from all use together,
    /// so only a rough guess at this one.
    pub(crate) guessed: bool,
}

/// What this rate has taught us; else the nearest learned rate, else the
/// overall estimate — both marked as guesses. Never a made-up multiplier.
pub(crate) fn minutes_at(device: &DeviceReading, hz: Option<u16>) -> Option<RateEstimate> {
    let left = device.percent.filter(|p| *p > 0)?;
    if !device.ok || device.charging {
        return None;
    }
    let learned = |rate: u16| {
        device
            .drain_by_rate
            .get(&rate)
            .and_then(|(points, ms)| drain_rate(Some(*points), Some(*ms), 3, 20 * 60_000))
    };
    let minutes = |rate: f64| (f64::from(left) / rate / 60_000.0).round() as u32;
    if let Some(hz) = hz {
        if let Some(rate) = learned(hz) {
            return Some(RateEstimate { minutes: minutes(rate), guessed: false });
        }
        let mut near: Vec<u16> = device.drain_by_rate.keys().copied().collect();
        near.sort_by_key(|rate| rate.abs_diff(hz));
        if let Some(rate) = near.into_iter().find_map(learned) {
            return Some(RateEstimate { minutes: minutes(rate), guessed: true });
        }
    }
    estimated_minutes_left(device).map(|minutes| RateEstimate { minutes, guessed: hz.is_some() })
}

/// Minutes left in this game: what the device has used in that game's own
/// matches, once there is enough of it; else the estimate at the rate.
pub(crate) fn minutes_in_game(device: &DeviceReading, exe: &str, hz: Option<u16>) -> Option<RateEstimate> {
    let left = device.percent.filter(|p| *p > 0)?;
    if !device.ok || device.charging {
        return None;
    }
    let learned = device
        .drain_by_game
        .get(&exe.to_ascii_lowercase())
        .and_then(|(points, ms)| drain_rate(Some(*points), Some(*ms), 3, 20 * 60_000));
    match learned {
        Some(rate) => Some(RateEstimate { minutes: (f64::from(left) / rate / 60_000.0).round() as u32, guessed: false }),
        None => minutes_at(device, hz),
    }
}

pub(crate) fn public_device(device: &DeviceReading) -> PublicDevice {
    let threshold = device.low_threshold.unwrap_or_else(|| default_low_threshold(device.kind));
    let percent = device.percent.filter(|_| device.ok);
    PublicDevice {
        id: public_key_of(&device.history_key.clone().unwrap_or_else(|| crate::history::device_state_key(device))),
        name: mask_addresses(&device.display_name()),
        brand: mask_addresses(&device.brand_label),
        kind: device.kind,
        connected: device.ok || device.present,
        percent,
        charging: device.ok && device.charging && !device.full,
        full: device.ok && device.full,
        low: !device.unverified && percent.is_some_and(|level| level < threshold),
        low_threshold: threshold,
        estimated_minutes_left: estimated_minutes_left(device),
        transport: device.transport.clone(),
        firmware: device.firmware.clone(),
        confidence: device.confidence.filter(|_| percent.is_some()),
    }
}

pub(crate) fn public_state(snapshot: &DeviceSnapshot) -> PublicState {
    let devices: Vec<PublicDevice> = snapshot
        .devices
        .iter()
        .filter(|d| (d.ok || d.present) && !d.receiver_only)
        .map(public_device)
        .collect();
    PublicState {
        schema: SCHEMA,
        app: "battery-hub",
        version: env!("CARGO_PKG_VERSION"),
        updated_at: snapshot.updated_at_ms,
        lowest: devices.iter().filter_map(|d| d.percent).min(),
        devices,
    }
}

// --- requests ----------------------------------------------------------------

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Route {
    Devices,
    /// The stream overlay page for an OBS browser source.
    Overlay,
    Events { key: String },
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Refusal(pub u16, pub &'static str);

/// A parsed request head: method, target and the headers that matter.
#[derive(Debug, Default)]
pub(crate) struct Head {
    pub(crate) method: String,
    pub(crate) target: String,
    pub(crate) host: Option<String>,
    pub(crate) origin: Option<String>,
    pub(crate) authorization: Option<String>,
    pub(crate) upgrade: Option<String>,
    pub(crate) ws_key: Option<String>,
    /// `Sec-Fetch-Site`: set by browsers on every request, even ones without
    /// an `Origin` (an `<img>` or `<script>` GET). Native clients never send it.
    pub(crate) fetch_site: Option<String>,
}

pub(crate) fn parse_head(text: &str) -> Option<Head> {
    let mut lines = text.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let mut head = Head {
        method: first.next()?.to_string(),
        target: first.next()?.to_string(),
        ..Head::default()
    };
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim().to_string();
        match name.trim().to_ascii_lowercase().as_str() {
            "host" => head.host = Some(value),
            "origin" => head.origin = Some(value),
            "authorization" => head.authorization = Some(value),
            "upgrade" => head.upgrade = Some(value),
            "sec-websocket-key" => head.ws_key = Some(value),
            "sec-fetch-site" => head.fetch_site = Some(value),
            _ => {}
        }
    }
    Some(head)
}

fn same(given: &str, secret: &str) -> bool {
    // The loop runs over the caller's input only, so neither the secret's
    // bytes nor its length show in the timing.
    let (given, secret) = (given.as_bytes(), secret.as_bytes());
    if secret.is_empty() {
        return false;
    }
    let mut diff = (given.len() != secret.len()) as u8;
    for (i, byte) in given.iter().enumerate() {
        diff |= byte ^ secret[i % secret.len()];
    }
    diff == 0
}

fn query_token(target: &str) -> Option<&str> {
    target
        .split_once('?')?
        .1
        .split('&')
        .find_map(|pair| pair.strip_prefix("token="))
}

/// Whether the request presented the token (when one is set).
fn has_token(head: &Head, token: &str) -> bool {
    let bearer = head
        .authorization
        .as_deref()
        .and_then(|value| value.strip_prefix("Bearer "))
        .map(str::trim);
    bearer.or_else(|| query_token(&head.target)).is_some_and(|given| same(given, token))
}

/// Decide what a request may have. `Ok` names the route and whether the
/// answer may carry CORS headers (only for a request that showed the token).
pub(crate) fn authorize(head: &Head, port: u16, token: Option<&str>) -> Result<(Route, bool), Refusal> {
    if head.method != "GET" {
        return Err(Refusal(405, "only GET"));
    }
    let host_ok = head.host.as_deref().is_some_and(|host| {
        host == format!("127.0.0.1:{port}") || host == format!("localhost:{port}")
    });
    if !host_ok {
        return Err(Refusal(403, "host must be 127.0.0.1"));
    }
    let token = token.filter(|t| !t.is_empty());
    let authenticated = token.is_some_and(|t| has_token(head, t));
    if token.is_some() && !authenticated {
        return Err(Refusal(401, "token required"));
    }
    let local_origin = head.origin.as_deref().is_none_or(|origin| {
        origin == format!("http://127.0.0.1:{port}") || origin == format!("http://localhost:{port}")
    });
    // A page on another site sends no Origin on a plain GET, but the browser
    // still marks it cross-site.
    let other_site = head
        .fetch_site
        .as_deref()
        .is_some_and(|site| site.eq_ignore_ascii_case("cross-site") || site.eq_ignore_ascii_case("same-site"));
    if (!local_origin || other_site) && !authenticated {
        return Err(Refusal(403, "browser requests need the token"));
    }
    let path = head.target.split('?').next().unwrap_or("");
    match path {
        "/devices" => Ok((Route::Devices, authenticated)),
        "/overlay" => Ok((Route::Overlay, authenticated)),
        "/events" => {
            let upgrade = head.upgrade.as_deref().is_some_and(|u| u.eq_ignore_ascii_case("websocket"));
            match (upgrade, head.ws_key.clone()) {
                (true, Some(key)) => Ok((Route::Events { key }, authenticated)),
                _ => Err(Refusal(426, "websocket only")),
            }
        }
        _ => Err(Refusal(404, "not found")),
    }
}

// --- the server ----------------------------------------------------------------

/// What Settings → General asks for.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ApiConfig {
    pub(crate) enabled: bool,
    pub(crate) port: u16,
    /// Read from Credential Manager by the tray, never sent by the WebView.
    #[serde(skip)]
    pub(crate) token: Option<String>,
}

impl Default for ApiConfig {
    fn default() -> Self {
        Self { enabled: false, port: DEFAULT_PORT, token: None }
    }
}

struct Running {
    config: ApiConfig,
    stop: Arc<AtomicBool>,
    accepting: std::thread::JoinHandle<()>,
}

/// The server's state in the tray process: what is running, the current
/// JSON, and the WebSocket clients waiting for the next one.
#[derive(Default)]
pub(crate) struct ApiState {
    running: Mutex<Option<Running>>,
    current: Arc<Mutex<String>>,
    /// The last state pushed, without its time: what "changed" is judged by.
    last_shape: Mutex<String>,
    subscribers: Arc<Mutex<Vec<Sender<String>>>>,
    connections: Arc<AtomicUsize>,
}

impl ApiState {
    /// Called after every poll: remember the state and push it to the
    /// WebSocket clients if anything but the time changed. Cheap when off.
    pub(crate) fn publish(&self, snapshot: &DeviceSnapshot) {
        if self.running.locked().is_none() {
            return;
        }
        let mut state = public_state(snapshot);
        let Ok(text) = serde_json::to_string(&state) else {
            return;
        };
        state.updated_at = 0;
        let shape = serde_json::to_string(&state).unwrap_or_default();
        *self.current.locked() = text.clone();
        let mut last = self.last_shape.locked();
        if *last != shape {
            *last = shape;
            drop(last);
            self.subscribers.locked().retain(|tx| tx.send(text.clone()).is_ok());
        }
    }

    /// Start, restart or stop the server to match `config`. A port that
    /// cannot be bound comes back as the reason, and nothing is left running.
    pub(crate) fn apply(&self, config: ApiConfig, snapshot: Option<&DeviceSnapshot>) -> Result<(), String> {
        let mut running = self.running.locked();
        if running.as_ref().is_some_and(|r| r.config == config) {
            return Ok(());
        }
        if let Some(old) = running.take() {
            old.stop.store(true, Ordering::Release);
            self.subscribers.locked().clear();
            // It holds the port until it ends, and a new token keeps the port.
            let _ = old.accepting.join();
        }
        if !config.enabled {
            return Ok(());
        }
        if config.port < 1024 {
            return Err("Choose a port from 1024 to 65535.".into());
        }
        let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, config.port)))
            .map_err(|err| format!("127.0.0.1:{}: {err}", config.port))?;
        listener.set_nonblocking(true).map_err(|err| err.to_string())?;
        if let Some(snapshot) = snapshot {
            let mut state = public_state(snapshot);
            if let Ok(text) = serde_json::to_string(&state) {
                *self.current.locked() = text;
            }
            // What a client connecting now is sent first, so the next poll
            // is only pushed if it says something new.
            state.updated_at = 0;
            *self.last_shape.locked() = serde_json::to_string(&state).unwrap_or_default();
        }
        let stop = Arc::new(AtomicBool::new(false));
        let worker = Worker {
            config: config.clone(),
            stop: stop.clone(),
            current: self.current.clone(),
            subscribers: self.subscribers.clone(),
            connections: self.connections.clone(),
        };
        let accepting = std::thread::spawn(move || worker.accept_loop(listener));
        devices::diagnostics::emit_line(&format!("[api] listening on 127.0.0.1:{}", config.port));
        *running = Some(Running { config, stop, accepting });
        Ok(())
    }
}

#[derive(Clone)]
struct Worker {
    config: ApiConfig,
    stop: Arc<AtomicBool>,
    current: Arc<Mutex<String>>,
    subscribers: Arc<Mutex<Vec<Sender<String>>>>,
    connections: Arc<AtomicUsize>,
}

impl Worker {
    fn accept_loop(self, listener: TcpListener) {
        while !self.stop.load(Ordering::Acquire) {
            match listener.accept() {
                Ok((stream, _)) => {
                    if self.connections.fetch_add(1, Ordering::AcqRel) >= MAX_CONNECTIONS {
                        self.connections.fetch_sub(1, Ordering::AcqRel);
                        let mut stream = stream;
                        let _ = respond(&mut stream, 503, "busy", "text/plain", false);
                        continue;
                    }
                    let worker = self.clone();
                    std::thread::spawn(move || {
                        if let Err(err) = worker.serve(stream) {
                            devices::diagnostics::emit_line(&format!("[api] connection: {err}"));
                        }
                        worker.connections.fetch_sub(1, Ordering::AcqRel);
                    });
                }
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(err) => {
                    devices::diagnostics::emit_line(&format!("[api] accept: {err}"));
                    std::thread::sleep(Duration::from_millis(500));
                }
            }
        }
        devices::diagnostics::emit_line("[api] stopped");
    }

    fn serve(&self, stream: TcpStream) -> std::io::Result<()> {
        stream.set_nonblocking(false)?;
        stream.set_read_timeout(Some(IO_TIMEOUT))?;
        stream.set_write_timeout(Some(IO_TIMEOUT))?;
        let mut reader = BufReader::new(stream.try_clone()?);
        let mut head_text = String::new();
        loop {
            let mut line = String::new();
            let read = (&mut reader).take((MAX_HEAD_BYTES - head_text.len()) as u64).read_line(&mut line)?;
            if read == 0 || head_text.len() + line.len() >= MAX_HEAD_BYTES {
                // Read what is left before answering: closing on unread input
                // resets the connection, and the client would never see why.
                let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
                let _ = std::io::copy(&mut (&mut reader).take(64 * 1024), &mut std::io::sink());
                let mut stream = stream;
                return respond(&mut stream, 431, "request too large", "text/plain", false);
            }
            if line == "\r\n" || line == "\n" {
                break;
            }
            head_text.push_str(line.trim_end_matches('\n').trim_end_matches('\r'));
            head_text.push_str("\r\n");
        }
        let mut stream = stream;
        let Some(head) = parse_head(&head_text) else {
            return respond(&mut stream, 400, "bad request", "text/plain", false);
        };
        match authorize(&head, self.config.port, self.config.token.as_deref()) {
            Err(Refusal(status, reason)) => respond(&mut stream, status, reason, "text/plain", false),
            Ok((Route::Devices, cors)) => {
                let body = self.current.locked().clone();
                respond(&mut stream, 200, &body, "application/json; charset=utf-8", cors)
            }
            Ok((Route::Overlay, _)) => respond_page(&mut stream, OVERLAY_PAGE, self.config.port),
            Ok((Route::Events { key }, _)) => self.events(stream, &key),
        }
    }

    fn events(&self, mut stream: TcpStream, key: &str) -> std::io::Result<()> {
        let accept = tungstenite::handshake::derive_accept_key(key.as_bytes());
        write!(
            stream,
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
        )?;
        stream.set_read_timeout(Some(Duration::from_millis(200)))?;
        let mut socket = tungstenite::WebSocket::from_raw_socket(stream, tungstenite::protocol::Role::Server, None);
        let (tx, rx): (Sender<String>, Receiver<String>) = mpsc::channel();
        self.subscribers.locked().push(tx);
        let first = self.current.locked().clone();
        if socket.send(tungstenite::Message::text(first)).is_err() {
            return Ok(());
        }
        loop {
            if self.stop.load(Ordering::Acquire) {
                let _ = socket.close(None);
                return Ok(());
            }
            match rx.recv_timeout(PING_EVERY) {
                Ok(text) => {
                    if socket.send(tungstenite::Message::text(text)).is_err() {
                        return Ok(());
                    }
                }
                Err(RecvTimeoutError::Timeout) => {
                    if socket.send(tungstenite::Message::Ping(Vec::new().into())).is_err() {
                        return Ok(());
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            }
            // Drain whatever the client sent (pongs, close), without waiting on it.
            loop {
                match socket.read() {
                    Ok(tungstenite::Message::Close(_)) => return Ok(()),
                    Ok(_) => continue,
                    Err(tungstenite::Error::Io(err))
                        if matches!(err.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) =>
                    {
                        break
                    }
                    Err(_) => return Ok(()),
                }
            }
        }
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        426 => "Upgrade Required",
        431 => "Request Header Fields Too Large",
        _ => "Service Unavailable",
    }
}

/// The overlay page, built into the app; see `overlay.html`.
const OVERLAY_PAGE: &str = include_str!("overlay.html");

/// A page of ours, locked down: its own inline script and style, and a
/// connection back to this server only. Device names reach it as text.
fn respond_page(stream: &mut TcpStream, body: &str, port: u16) -> std::io::Result<()> {
    let policy = format!(
        "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self' ws://127.0.0.1:{port} ws://localhost:{port}; base-uri 'none'; form-action 'none'; frame-ancestors 'none'"
    );
    write!(
        stream,
        "HTTP/1.1 200 OK{CRLF}Content-Type: text/html; charset=utf-8{CRLF}Content-Length: {}{CRLF}Cache-Control: no-store{CRLF}X-Content-Type-Options: nosniff{CRLF}Referrer-Policy: no-referrer{CRLF}Content-Security-Policy: {policy}{CRLF}Connection: close{CRLF}{CRLF}{body}",
        body.len()
    )?;
    stream.flush()
}

/// Header line end.
const CRLF: &str = "\r\n";

fn respond(stream: &mut TcpStream, status: u16, body: &str, kind: &str, cors: bool) -> std::io::Result<()> {
    let cors = if cors {
        "Access-Control-Allow-Origin: *\r\nAccess-Control-Allow-Headers: Authorization\r\n"
    } else {
        ""
    };
    let auth = if status == 401 { "WWW-Authenticate: Bearer\r\n" } else { "" };
    write!(
        stream,
        "HTTP/1.1 {status} {}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n{cors}{auth}Connection: close\r\n\r\n{body}",
        reason(status),
        body.len()
    )?;
    stream.flush()
}

#[cfg(test)]
mod tests {
    #[test]
    fn no_panic_on_any_request_head() {
        let seed = b"GET /devices?token=x HTTP/1.1\r\nHost: 127.0.0.1:47821\r\nOrigin: null\r\n\r\n";
        for input in crate::devices::fuzz_inputs(&[seed]) {
            if let Some(head) = parse_head(&String::from_utf8_lossy(&input)) {
                let _ = authorize(&head, 47821, Some("s3cret"));
                let _ = authorize(&head, 47821, None);
            }
        }
    }

    use super::*;

    fn head(target: &str, extra: &[(&str, &str)]) -> Head {
        let mut text = format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1:47821\r\n");
        for (name, value) in extra {
            text.push_str(&format!("{name}: {value}\r\n"));
        }
        parse_head(&text).unwrap()
    }

    #[test]
    fn devices_are_served_to_local_clients() {
        assert_eq!(authorize(&head("/devices", &[]), 47821, None), Ok((Route::Devices, false)));
        assert_eq!(
            authorize(&head("/devices", &[("Origin", "http://localhost:47821")]), 47821, None),
            Ok((Route::Devices, false))
        );
    }

    #[test]
    fn a_rebinding_host_or_another_site_is_refused() {
        let rebinding = parse_head("GET /devices HTTP/1.1\r\nHost: evil.example:47821\r\n").unwrap();
        assert_eq!(authorize(&rebinding, 47821, None), Err(Refusal(403, "host must be 127.0.0.1")));
        let no_host = parse_head("GET /devices HTTP/1.1\r\n").unwrap();
        assert!(authorize(&no_host, 47821, None).is_err());
        let site = head("/devices", &[("Origin", "https://evil.example")]);
        assert_eq!(authorize(&site, 47821, None), Err(Refusal(403, "browser requests need the token")));
        let sandboxed = head("/events", &[("Origin", "null"), ("Upgrade", "websocket"), ("Sec-WebSocket-Key", "x")]);
        assert!(authorize(&sandboxed, 47821, None).is_err(), "a sandboxed frame is a browser too");
        // An <img> or <script> GET carries no Origin, only Sec-Fetch-Site.
        let img = head("/devices", &[("Sec-Fetch-Site", "cross-site")]);
        assert_eq!(authorize(&img, 47821, None), Err(Refusal(403, "browser requests need the token")));
        assert!(authorize(&head("/devices", &[("Sec-Fetch-Site", "same-site")]), 47821, None).is_err());
        // Typed into the address bar, or the page this server itself serves.
        assert!(authorize(&head("/devices", &[("Sec-Fetch-Site", "none")]), 47821, None).is_ok());
        assert!(authorize(&head("/devices", &[("Sec-Fetch-Site", "same-origin")]), 47821, None).is_ok());
        // With the token a cross-site page (OBS browser source) is fine.
        let obs = head("/devices?token=s3cret", &[("Sec-Fetch-Site", "cross-site")]);
        assert_eq!(authorize(&obs, 47821, Some("s3cret")), Ok((Route::Devices, true)));
    }

    #[test]
    fn token_comparison_is_exact() {
        assert!(same("s3cret", "s3cret"));
        assert!(!same("s3cre", "s3cret"));
        assert!(!same("s3crets3cret", "s3cret"), "a repeat of the secret is not the secret");
        assert!(!same("", "s3cret"));
        assert!(!same("", ""));
    }

    #[test]
    fn a_token_is_required_once_set_and_opens_cors() {
        assert_eq!(authorize(&head("/devices", &[]), 47821, Some("s3cret")), Err(Refusal(401, "token required")));
        assert_eq!(
            authorize(&head("/devices", &[("Authorization", "Bearer s3cret")]), 47821, Some("s3cret")),
            Ok((Route::Devices, true))
        );
        assert_eq!(authorize(&head("/devices?token=s3cret", &[]), 47821, Some("s3cret")), Ok((Route::Devices, true)));
        assert!(authorize(&head("/devices?token=s3cre", &[]), 47821, Some("s3cret")).is_err());
        // With the token, a browser page (OBS, a local HTML file) may read it.
        let obs = head("/devices?token=s3cret", &[("Origin", "null")]);
        assert_eq!(authorize(&obs, 47821, Some("s3cret")), Ok((Route::Devices, true)));
        // An empty token is no token.
        assert_eq!(authorize(&head("/devices", &[]), 47821, Some("")), Ok((Route::Devices, false)));
    }

    #[test]
    fn the_overlay_page_is_served_under_the_same_rules() {
        assert_eq!(authorize(&head("/overlay", &[]), 47821, None), Ok((Route::Overlay, false)));
        assert_eq!(
            authorize(&head("/overlay?token=s3cret&kinds=mouse", &[]), 47821, Some("s3cret")),
            Ok((Route::Overlay, true))
        );
        assert!(authorize(&head("/overlay", &[]), 47821, Some("s3cret")).is_err(), "token still required");
        assert!(OVERLAY_PAGE.contains("textContent = d.name"), "names are written as text, never markup");
    }

    #[test]
    fn only_get_on_known_paths_and_websocket_on_events() {
        let post = parse_head("POST /devices HTTP/1.1\r\nHost: 127.0.0.1:47821\r\n").unwrap();
        assert_eq!(authorize(&post, 47821, None), Err(Refusal(405, "only GET")));
        assert_eq!(authorize(&head("/", &[]), 47821, None), Err(Refusal(404, "not found")));
        assert_eq!(authorize(&head("/events", &[]), 47821, None), Err(Refusal(426, "websocket only")));
        let ws = head("/events", &[("Upgrade", "WebSocket"), ("Sec-WebSocket-Key", "dGhlIHNhbXBsZSBub25jZQ==")]);
        assert_eq!(
            authorize(&ws, 47821, None),
            Ok((Route::Events { key: "dGhlIHNhbXBsZSBub25jZQ==".into() }, false))
        );
    }

    #[test]
    fn the_public_shape_never_invents_a_level() {
        let brand = devices::Brand::new("Logitech");
        let mut mouse = DeviceReading::ok(brand.clone(), "PRO X2", "2.4 GHz", 15, false)
            .identified_as("receiver:1", "Logitech", "PRO X2");
        mouse.kind = DeviceKind::Mouse;
        mouse.history_key = Some("model:logitech:prox2".into());
        let public = public_device(&mouse);
        assert_eq!(public.id, "model:logitech:prox2");
        assert_eq!(public.percent, Some(15));
        assert!(public.low, "15 < 20 for a mouse");
        assert_eq!(public.estimated_minutes_left, None, "nothing measured yet");
        let mut asleep = mouse.clone();
        asleep.ok = false;
        asleep.present = true;
        let public = public_device(&asleep);
        assert!(public.connected);
        assert_eq!(public.percent, None);
        assert!(!public.low);
    }

    #[test]
    fn the_estimate_follows_the_dashboard_rule() {
        let mut device = DeviceReading::ok(devices::Brand::new("X"), "x", "2.4 GHz", 60, false);
        assert_eq!(estimated_minutes_left(&device), None);
        // 20 points in 10 hours of use: 60% lasts 30 hours.
        device.consumed_percent = Some(20);
        device.battery_active_ms = Some(10 * 3_600_000);
        assert_eq!(estimated_minutes_left(&device), Some(30 * 60));
        device.charging = true;
        assert_eq!(estimated_minutes_left(&device), None, "not while charging");
    }

    #[test]
    fn a_rate_is_judged_by_its_own_drain_and_otherwise_marked_a_guess() {
        let mut device = DeviceReading::ok(devices::Brand::new("X"), "x", "2.4 GHz", 30, false);
        assert_eq!(minutes_at(&device, Some(4000)), None, "nothing learned");
        // 1000 Hz: 3 points an hour → 30% is 10 hours.
        device.drain_by_rate.insert(1000, (6, 2 * 3_600_000));
        assert_eq!(minutes_at(&device, Some(1000)), Some(RateEstimate { minutes: 600, guessed: false }));
        assert_eq!(minutes_at(&device, Some(4000)), Some(RateEstimate { minutes: 600, guessed: true }));
        // 4000 Hz learned: 9 points an hour → 200 minutes, no longer a guess.
        device.drain_by_rate.insert(4000, (9, 3_600_000));
        assert_eq!(minutes_at(&device, Some(4000)), Some(RateEstimate { minutes: 200, guessed: false }));
        // Too little at a rate is not a lesson yet.
        device.drain_by_rate.insert(8000, (1, 60_000));
        assert_eq!(minutes_at(&device, Some(8000)), Some(RateEstimate { minutes: 200, guessed: true }));
    }

    #[test]
    fn the_id_carries_no_address_and_is_the_same_with_or_without_the_history_pass() {
        let mut pad = DeviceReading::ok(devices::Brand::new("X"), "Pad", "Bluetooth", 40, false)
            .identified_as("bluetooth:001122334455", "", "");
        // `--json` has no history pass; the tray stores the same key.
        let cli = public_device(&pad);
        pad.history_key = Some(crate::history::device_state_key(&pad));
        assert_eq!(public_device(&pad).id, cli.id);
        assert!(cli.id.starts_with("id:h") && cli.id.ends_with(":Device"), "{}", cli.id);
        assert!(!crate::public_id::tests::has_address(&serde_json::to_string(&cli).unwrap()));
    }

    #[test]
    fn a_device_named_after_its_address_goes_out_without_it() {
        let mut unnamed = DeviceReading::ok(devices::Brand::generic(), "Bluetooth 00:11:22:33:44:55", "Bluetooth LE", 40, false);
        unnamed.history_key = Some(crate::history::charge_history_key(&unnamed, std::slice::from_ref(&unnamed)));
        // An unknown maker's brand is spelled from what Windows calls it.
        let brand = devices::Brand::classify("Pad001122334455", "");
        assert!(brand.label().contains("001122334455"));
        let branded = DeviceReading::ok(brand, "Travel Pad", "2.4 GHz", 40, false);
        for device in [unnamed, branded] {
            let text = serde_json::to_string(&public_device(&device)).unwrap();
            assert!(!crate::public_id::tests::squeezed(&text).contains("001122334455"), "{text}");
        }
    }

    #[test]
    fn the_state_names_the_schema_and_the_lowest_level() {
        let brand = devices::Brand::new("X");
        let a = DeviceReading::ok(brand.clone(), "a", "2.4 GHz", 40, false);
        let b = DeviceReading::ok(brand, "b", "2.4 GHz", 70, false);
        let snapshot = DeviceSnapshot {
            devices: vec![a.clone(), b],
            online: vec![],
            updated_at_ms: 5,
            primary: (&a).into(),
        };
        let state = public_state(&snapshot);
        assert_eq!(state.schema, 1);
        assert_eq!(state.lowest, Some(40));
        let json = serde_json::to_value(&state).unwrap();
        assert!(json["devices"][0]["estimatedMinutesLeft"].is_null());
        assert_eq!(json["devices"][0]["lowThreshold"], 20);
    }

    #[test]
    fn the_websocket_sends_the_state_then_each_change() {
        let api = ApiState::default();
        let port = 48_000 + (std::process::id() % 90) as u16;
        let brand = devices::Brand::new("X");
        let mut mouse = DeviceReading::ok(brand, "mouse", "2.4 GHz", 50, false);
        let snapshot = |device: &DeviceReading, at: u64| DeviceSnapshot {
            devices: vec![device.clone()],
            online: vec![],
            updated_at_ms: at,
            primary: device.into(),
        };
        api.apply(ApiConfig { enabled: true, port, token: None }, Some(&snapshot(&mouse, 1))).unwrap();
        let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let (mut socket, _) = tungstenite::client(format!("ws://127.0.0.1:{port}/events"), stream).unwrap();
        let first = socket.read().unwrap().into_text().unwrap();
        assert!(first.contains("\"percent\":50"), "{first}");
        // Only the time changing is not news; a new level is.
        api.publish(&snapshot(&mouse, 2));
        mouse.percent = Some(49);
        api.publish(&snapshot(&mouse, 3));
        let next = socket.read().unwrap().into_text().unwrap();
        assert!(next.contains("\"percent\":49"), "{next}");
        api.apply(ApiConfig::default(), None).unwrap();
    }

    #[test]
    fn a_live_server_answers_and_refuses() {
        let api = ApiState::default();
        let port = 47_900 + (std::process::id() % 90) as u16;
        api.apply(ApiConfig { enabled: true, port, token: None }, None).unwrap();
        let fetch = |request: String| {
            let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
            stream.write_all(request.as_bytes()).unwrap();
            let mut answer = String::new();
            stream.read_to_string(&mut answer).unwrap();
            answer
        };
        let ok = fetch(format!("GET /devices HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"));
        assert!(ok.starts_with("HTTP/1.1 200"), "{ok}");
        let bad = fetch(format!("GET /devices HTTP/1.1\r\nHost: attacker:{port}\r\n\r\n"));
        assert!(bad.starts_with("HTTP/1.1 403"), "{bad}");
        let huge = fetch(format!("GET /devices HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX: {}\r\n\r\n", "a".repeat(10_000)));
        assert!(huge.starts_with("HTTP/1.1 431"), "{huge}");
        // Taking the port twice fails with a reason; stopping frees it.
        let second = ApiState::default();
        assert!(second.apply(ApiConfig { enabled: true, port, token: None }, None).is_err());
        api.apply(ApiConfig::default(), None).unwrap();
        assert!(second.apply(ApiConfig { enabled: true, port, token: None }, None).is_ok());
        // A new token on the same port, with a client still connected.
        let _client = TcpStream::connect(("127.0.0.1", port)).unwrap();
        second.apply(ApiConfig { enabled: true, port, token: Some("s3cret".into()) }, None).unwrap();
        let refused = fetch(format!("GET /devices HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"));
        assert!(refused.starts_with("HTTP/1.1 401"), "{refused}");
        second.apply(ApiConfig::default(), None).unwrap();
    }
}
