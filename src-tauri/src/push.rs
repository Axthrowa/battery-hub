// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Phone notifications through ntfy or Pushover, sent by the tray process.
//!
//! The parts that work like passwords (the ntfy topic, the Pushover keys,
//! and since 0.4.0 the local API token and the smart-plug webhook address)
//! are kept in the Windows Credential Manager under "Battery Hub/…", never in
//! settings.json: that file is mirrored into the WebView's localStorage and
//! is plain text on disk. The WebView can store or clear them and ask
//! whether they are set, but cannot read them back.

use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use tauri::State;

use crate::{devices, LockExt, Shared};

const PUSHOVER_URL: &str = "https://api.pushover.net/1/messages.json";
pub(crate) const DEFAULT_NTFY_SERVER: &str = "https://ntfy.sh";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Secret {
    NtfyTopic,
    PushoverToken,
    PushoverUser,
    /// The local API's token (`api`).
    ApiToken,
    /// The smart-plug addresses (`webhook`), one per line: whoever has one
    /// can trigger it.
    WebhookUrl,
    /// The key the webhook body is signed with (HMAC-SHA256).
    WebhookSigning,
    /// The MQTT broker's password (`mqtt`).
    MqttPassword,
}

impl Secret {
    fn from_name(name: &str) -> Option<Self> {
        match name {
            "ntfyTopic" => Some(Self::NtfyTopic),
            "pushoverToken" => Some(Self::PushoverToken),
            "pushoverUser" => Some(Self::PushoverUser),
            "apiToken" => Some(Self::ApiToken),
            "webhookUrl" => Some(Self::WebhookUrl),
            "webhookSecret" => Some(Self::WebhookSigning),
            "mqttPassword" => Some(Self::MqttPassword),
            _ => None,
        }
    }

    fn target(self) -> &'static str {
        match self {
            Self::NtfyTopic => "Battery Hub/ntfy-topic",
            Self::PushoverToken => "Battery Hub/pushover-token",
            Self::PushoverUser => "Battery Hub/pushover-user",
            Self::ApiToken => "Battery Hub/api-token",
            Self::WebhookUrl => "Battery Hub/webhook-url",
            Self::WebhookSigning => "Battery Hub/webhook-secret",
            Self::MqttPassword => "Battery Hub/mqtt-password",
        }
    }

    /// What a value has to look like, so a typo is caught before a test send.
    fn valid(self, value: &str) -> bool {
        match self {
            // ntfy topics: letters, digits, '-' and '_'. A long one is a
            // password nobody can guess, which is what keeps it private.
            Self::NtfyTopic => (1..=64).contains(&value.len()) && value.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'),
            // Pushover keys are 30 letters and digits.
            Self::PushoverToken | Self::PushoverUser => value.len() == 30 && value.chars().all(|c| c.is_ascii_alphanumeric()),
            // What Settings generates: 32 URL-safe base64 characters.
            Self::ApiToken => (16..=64).contains(&value.len()) && value.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'),
            Self::WebhookUrl => crate::webhook::valid_targets(value),
            Self::WebhookSigning => (16..=128).contains(&value.len()) && value.chars().all(|c| c.is_ascii_graphic()),
            Self::MqttPassword => (1..=256).contains(&value.len()) && !value.chars().any(char::is_control),
        }
    }
}

#[cfg(windows)]
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
pub(crate) fn write_secret(secret: Secret, value: Option<&str>) -> Result<(), String> {
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Security::Credentials::{
        CredDeleteW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC,
    };
    let mut target = wide(secret.target());
    match value {
        None => {
            // Deleting what is not there is not an error.
            // SAFETY: `target` is NUL-terminated and outlives the call.
            let _ = unsafe { CredDeleteW(PCWSTR(target.as_ptr()), CRED_TYPE_GENERIC, None) };
            Ok(())
        }
        Some(value) => {
            let mut user = wide("Battery Hub");
            let mut blob = value.as_bytes().to_vec();
            let credential = CREDENTIALW {
                Type: CRED_TYPE_GENERIC,
                TargetName: PWSTR(target.as_mut_ptr()),
                CredentialBlobSize: blob.len() as u32,
                CredentialBlob: blob.as_mut_ptr(),
                Persist: CRED_PERSIST_LOCAL_MACHINE,
                UserName: PWSTR(user.as_mut_ptr()),
                ..Default::default()
            };
            // SAFETY: `credential` points at `target` and `blob`, which both outlive the call.
            unsafe { CredWriteW(&credential, 0) }.map_err(|err| err.to_string())
        }
    }
}

#[cfg(windows)]
pub(crate) fn read_secret(secret: Secret) -> Option<String> {
    use windows::core::PCWSTR;
    use windows::Win32::Security::Credentials::{CredFree, CredReadW, CREDENTIALW, CRED_TYPE_GENERIC};
    let target = wide(secret.target());
    let mut found: *mut CREDENTIALW = std::ptr::null_mut();
    // SAFETY: `target` is NUL-terminated; `found` is a valid out-pointer.
    unsafe { CredReadW(PCWSTR(target.as_ptr()), CRED_TYPE_GENERIC, None, &mut found) }.ok()?;
    if found.is_null() {
        return None;
    }
    // SAFETY: CredReadW succeeded, so `found` points to a CREDENTIALW whose blob holds CredentialBlobSize bytes; it is copied, then freed once and not used again.
    let value = unsafe {
        let credential = &*found;
        let bytes = std::slice::from_raw_parts(credential.CredentialBlob, credential.CredentialBlobSize as usize);
        let text = String::from_utf8(bytes.to_vec()).ok();
        CredFree(found.cast());
        text
    };
    value.filter(|v| !v.is_empty())
}

#[cfg(not(windows))]
pub(crate) fn write_secret(_secret: Secret, _value: Option<&str>) -> Result<(), String> {
    Err("Phone notifications need Windows.".into())
}

#[cfg(not(windows))]
pub(crate) fn read_secret(_secret: Secret) -> Option<String> {
    None
}

/// Which alert a phone message is for; each can be switched on or off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PushEvent {
    Low,
    Full,
    Reminder,
    Test,
}

/// One message, ready to post.
#[derive(Debug, PartialEq)]
pub(crate) enum Request {
    Ntfy { url: String, body: serde_json::Value },
    Pushover { form: Vec<(&'static str, String)> },
}

/// Where a self-hosted ntfy lives; only http(s) addresses are accepted.
/// The same rules as a webhook address: http(s), a host, no `user:pass@`.
pub(crate) fn valid_server(server: &str) -> bool {
    crate::webhook::valid_url(server)
}

/// Build the request for `channel`, or say what is missing.
pub(crate) fn request(
    channel: &str,
    server: &str,
    secrets: impl Fn(Secret) -> Option<String>,
    event: PushEvent,
    title: &str,
    body: &str,
) -> Result<Request, String> {
    // A low battery and a reminder want attention; a full charge does not.
    let urgent = matches!(event, PushEvent::Low);
    match channel {
        "ntfy" => {
            let topic = secrets(Secret::NtfyTopic).ok_or("No ntfy topic is set.")?;
            let server = if server.trim().is_empty() { DEFAULT_NTFY_SERVER } else { server.trim() };
            if !valid_server(server) {
                return Err("The ntfy server must be an http:// or https:// address.".into());
            }
            Ok(Request::Ntfy {
                url: server.trim_end_matches('/').to_string(),
                body: serde_json::json!({
                    "topic": topic,
                    "title": title,
                    "message": body,
                    "priority": if urgent { 4 } else { 3 },
                    "tags": ["battery"],
                }),
            })
        }
        "pushover" => {
            let token = secrets(Secret::PushoverToken).ok_or("No Pushover application token is set.")?;
            let user = secrets(Secret::PushoverUser).ok_or("No Pushover user key is set.")?;
            Ok(Request::Pushover {
                form: vec![
                    ("token", token),
                    ("user", user),
                    ("title", title.to_string()),
                    ("message", body.to_string()),
                    ("priority", if urgent { "1" } else { "0" }.to_string()),
                ],
            })
        }
        _ => Err("Phone notifications are off.".into()),
    }
}

fn post(request: Request) -> Result<(), String> {
    crate::net::allowed()?;
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(15))
        .user_agent(format!("BatteryHub/{}", env!("CARGO_PKG_VERSION")))
        // A 307/308 would resend the topic or the Pushover keys elsewhere.
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| e.to_string())?;
    let response = match request {
        Request::Ntfy { url, body } => client.post(url).json(&body).send(),
        Request::Pushover { form } => client.post(PUSHOVER_URL).form(&form).send(),
    }
    .map_err(|e| e.to_string())?;
    if response.status().is_success() {
        Ok(())
    } else {
        Err(format!("The service answered {}.", response.status()))
    }
}

/// Send an alert to the phone if the user turned that alert on. Runs on its
/// own thread: a slow network must not hold up the poll.
pub(crate) fn send(shared: &Shared, event: PushEvent, title: &str, body: &str) {
    let (channel, server, wanted) = {
        let alerts = shared.alerts.locked();
        let wanted = match event {
            PushEvent::Low => alerts.push_low,
            PushEvent::Full => alerts.push_full,
            PushEvent::Reminder => alerts.push_reminder,
            PushEvent::Test => true,
        };
        (alerts.push_channel.clone(), alerts.ntfy_server.clone(), wanted)
    };
    if !wanted || channel == "off" || channel.is_empty() {
        return;
    }
    let (title, body) = (title.to_string(), body.to_string());
    std::thread::spawn(move || {
        let outcome = request(&channel, &server, read_secret, event, &title, &body).and_then(post);
        match outcome {
            Ok(()) => devices::diagnostics::emit_line(&format!("[push] {channel}: sent")),
            Err(err) => devices::diagnostics::emit_line(&format!("[push] {channel}: {err}")),
        }
    });
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SecretStatus {
    ntfy_topic: bool,
    pushover_token: bool,
    pushover_user: bool,
    api_token: bool,
    webhook_url: bool,
    webhook_secret: bool,
    mqtt_password: bool,
}

/// Which secrets are stored, without their values.
#[tauri::command]
pub(crate) fn push_secret_status() -> SecretStatus {
    SecretStatus {
        ntfy_topic: read_secret(Secret::NtfyTopic).is_some(),
        pushover_token: read_secret(Secret::PushoverToken).is_some(),
        pushover_user: read_secret(Secret::PushoverUser).is_some(),
        api_token: read_secret(Secret::ApiToken).is_some(),
        webhook_url: read_secret(Secret::WebhookUrl).is_some(),
        webhook_secret: read_secret(Secret::WebhookSigning).is_some(),
        mqtt_password: read_secret(Secret::MqttPassword).is_some(),
    }
}

/// Store a secret, or clear it with "".
#[tauri::command]
pub(crate) fn set_push_secret(name: String, value: String) -> Result<(), String> {
    let secret = Secret::from_name(&name).ok_or("Unknown setting.")?;
    let value = value.trim();
    if value.is_empty() {
        return write_secret(secret, None);
    }
    if !secret.valid(value) {
        return Err(match secret {
            Secret::NtfyTopic => "A topic is 1–64 letters, digits, '-' or '_'.".into(),
            Secret::ApiToken => "A token is 16–64 letters, digits, '-' or '_'.".into(),
            Secret::WebhookUrl => "Enter one to five http:// or https:// addresses, one per line.".into(),
            Secret::WebhookSigning => "A signing secret is 16–128 characters, no spaces.".into(),
            Secret::MqttPassword => "A password is 1–256 characters.".into(),
            _ => "Pushover keys are 30 letters and digits.".into(),
        });
    }
    write_secret(secret, Some(value))
}

/// The "Send test" button: says whether the message got through, and why not.
#[tauri::command]
pub(crate) async fn test_push(state: State<'_, Arc<Shared>>) -> Result<(), String> {
    let (channel, server, lang) = {
        let alerts = state.alerts.locked();
        (alerts.push_channel.clone(), alerts.ntfy_server.clone(), crate::i18n::Lang::of(&state.locale.locked()))
    };
    let (title, body) = ("Battery Hub", lang.push_test());
    tauri::async_runtime::spawn_blocking(move || {
        request(&channel, &server, read_secret, PushEvent::Test, title, body).and_then(post)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_server_follows_the_webhook_rules() {
        assert!(super::valid_server("https://ntfy.sh"));
        assert!(super::valid_server("http://192.168.1.5:8080"));
        assert!(!super::valid_server("https://user:pass@ntfy.example"), "no credentials in the address");
        assert!(!super::valid_server("ftp://ntfy.sh"));
        assert!(!super::valid_server("https://"));
    }

    use super::*;

    fn secrets(secret: Secret) -> Option<String> {
        Some(match secret {
            Secret::NtfyTopic => "bh-test-topic".into(),
            Secret::PushoverToken => "a".repeat(30),
            Secret::PushoverUser => "u".repeat(30),
            Secret::ApiToken | Secret::WebhookUrl | Secret::WebhookSigning | Secret::MqttPassword => return None,
        })
    }

    #[test]
    fn ntfy_is_posted_as_json_so_turkish_titles_survive() {
        let built = request("ntfy", "https://ntfy.example.org/", secrets, PushEvent::Low, "Düşük pil", "Fare %12").unwrap();
        let Request::Ntfy { url, body } = built else { panic!() };
        assert_eq!(url, "https://ntfy.example.org");
        assert_eq!(body["topic"], "bh-test-topic");
        assert_eq!(body["title"], "Düşük pil");
        assert_eq!(body["priority"], 4);
        let default = request("ntfy", "", secrets, PushEvent::Full, "t", "b").unwrap();
        assert!(matches!(default, Request::Ntfy { ref url, .. } if url == DEFAULT_NTFY_SERVER));
    }

    #[test]
    fn pushover_gets_its_keys_and_a_priority() {
        let Request::Pushover { form } = request("pushover", "", secrets, PushEvent::Full, "t", "b").unwrap() else {
            panic!()
        };
        assert!(form.contains(&("priority", "0".into())));
        assert!(form.iter().any(|(k, v)| *k == "token" && v.len() == 30));
    }

    #[test]
    fn what_is_missing_or_wrong_is_said() {
        let none = |_: Secret| None;
        assert_eq!(request("ntfy", "", none, PushEvent::Test, "t", "b"), Err("No ntfy topic is set.".into()));
        assert!(request("pushover", "", none, PushEvent::Test, "t", "b").is_err());
        assert!(request("ntfy", "ftp://x", secrets, PushEvent::Test, "t", "b").is_err());
        assert!(request("off", "", secrets, PushEvent::Test, "t", "b").is_err());
    }

    #[test]
    fn secrets_are_checked_before_they_are_stored() {
        assert!(Secret::NtfyTopic.valid("battery_hub-7f3k"));
        assert!(!Secret::NtfyTopic.valid("has space"));
        assert!(!Secret::NtfyTopic.valid(""));
        assert!(Secret::PushoverToken.valid(&"x".repeat(30)));
        assert!(!Secret::PushoverUser.valid("short"));
        assert_eq!(Secret::from_name("nope"), None);
    }
}
