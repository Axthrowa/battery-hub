// Copyright (c) 2026 AxthrowA. All rights reserved.
//! One switch for everything that leaves this PC (Settings → General →
//! "What leaves this PC"). Every outgoing request goes through one of five
//! places, and each asks `allowed()` first: the update check and download
//! (`updater`), product pictures from makers' sites (`images`), phone alerts
//! (`push`), the smart-plug webhook (`webhook`) and device reports
//! (`report`). The local API only listens on 127.0.0.1 and is not affected.

use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use reqwest::blocking::Client;

static OFFLINE: AtomicBool = AtomicBool::new(false);

pub(crate) const REFUSED: &str = "Offline mode is on: Battery Hub sends nothing over the network.";

pub(crate) fn set_offline(offline: bool) {
    OFFLINE.store(offline, Ordering::Relaxed);
}

pub(crate) fn offline() -> bool {
    OFFLINE.load(Ordering::Relaxed)
}

/// `Err` with the reason when offline mode is on.
pub(crate) fn allowed() -> Result<(), String> {
    if offline() {
        Err(REFUSED.into())
    } else {
        Ok(())
    }
}

/// A host on this PC or this network: a private, loopback or link-local
/// address, a bare name, or a `.local` / `.lan` / `.home.arpa` / `.internal`
/// name. Anything else is only called encrypted (`webhook`, `push`, `mqtt`);
/// `plainHttpRemote` in `src/lib/address.ts` is the window's copy.
pub(crate) fn private_host(host: &str) -> bool {
    let host = host.trim().trim_start_matches('[').trim_end_matches(']');
    if host.contains(['/', '\\', '?', '#', '@']) {
        return false;
    }
    // The URL parser reads an address the way it will be called: 0x08080808
    // and 134744072 are 8.8.8.8, not bare names.
    let url = if host.contains(':') { format!("http://[{host}]/") } else { format!("http://{host}/") };
    let Ok(url) = reqwest::Url::parse(&url) else {
        return false;
    };
    let host = url.host_str().unwrap_or("").trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = host.parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(v4) => v4.is_private() || v4.is_loopback() || v4.is_link_local(),
            IpAddr::V6(v6) => v6.is_loopback() || (v6.segments()[0] & 0xfe00) == 0xfc00 || (v6.segments()[0] & 0xffc0) == 0xfe80,
        };
    }
    // "nas" is looked up on this network, "nas." only on the internet.
    if !host.contains('.') {
        return true;
    }
    let host = host.strip_suffix('.').unwrap_or(host);
    host == "localhost" || [".local", ".lan", ".home.arpa", ".internal"].iter().any(|suffix| host.ends_with(suffix))
}

/// Whether a call may go through the proxy Windows or HTTP_PROXY names. A
/// plain one may not: it is only allowed on this network, and the proxy can be
/// outside it.
fn uses_proxy(url: &str) -> bool {
    reqwest::Url::parse(url.trim()).is_ok_and(|url| url.scheme() != "http")
}

/// The client a user's own address is called with. No redirects: a 307/308
/// would resend the body, and the keys in it, elsewhere.
pub(crate) fn client_for(url: &str, timeout: Duration) -> Result<Client, String> {
    let mut client = Client::builder()
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(format!("BatteryHub/{}", env!("CARGO_PKG_VERSION")));
    if !uses_proxy(url) {
        client = client.no_proxy();
    }
    client.build().map_err(redacted)
}

/// The host of an address, for the log and error texts: the rest of it can
/// be a password.
pub(crate) fn host_of(url: &str) -> String {
    reqwest::Url::parse(url.trim())
        .ok()
        .and_then(|url| url.host_str().map(str::to_string))
        .unwrap_or_else(|| "unreadable address".into())
}

/// A request error without its address, which reqwest would add to the text.
pub(crate) fn redacted(err: reqwest::Error) -> String {
    err.without_url().to_string()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A port on this PC nothing listens on: bound once, so free, and closed.
    pub(crate) fn closed_port() -> u16 {
        std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
    }

    // `src/lib/address.test.ts` checks the same hosts.
    #[test]
    fn one_rule_for_this_network() {
        for host in [
            "192.168.1.5", "10.0.0.2", "172.16.4.1", "127.0.0.1", "169.254.1.1", "::1", "fd00::5", "fe80::1", "nas",
            "homeassistant.local", "box.lan", "hub.home.arpa", "x.internal", "localhost",
        ] {
            assert!(private_host(host), "{host}");
        }
        for host in ["example.com", "8.8.8.8", "172.32.0.1", "2001:db8::1", "local.example.com", ""] {
            assert!(!private_host(host), "{host}");
        }
    }

    #[test]
    fn a_host_is_read_the_way_it_will_be_called() {
        for host in ["[fd00::5]", "NAS.LAN", "nas.lan.", "192.168.1.5.", "3232235781", "0xC0A80105", "0300.0250.1.5"] {
            assert!(private_host(host), "{host}");
        }
        for host in [
            "[2001:db8::1]", "Example.COM.", "ai.", "134744072", "0x08080808", "010.010.010.010", "::ffff:8.8.8.8", "0.0.0.0",
            "notlocal.lan.example.com", "192.168.1.5@example.com", "nas/x", "192.168.1.5:80", ".",
        ] {
            assert!(!private_host(host), "{host}");
        }
    }

    #[test]
    fn a_url_is_named_by_its_host_only() {
        assert_eq!(host_of("https://user:pass@Example.com:8443/secret?x=1"), "example.com");
        assert_eq!(host_of("http://[fd00::5]:8080/secret"), "[fd00::5]");
        assert_eq!(host_of("secret words"), "unreadable address");
    }

    #[test]
    fn a_plain_call_goes_straight_to_its_host() {
        assert!(uses_proxy("https://example.com/hook") && uses_proxy(" HTTPS://nas.lan "));
        assert!(!uses_proxy("http://192.168.1.5/hook") && !uses_proxy("HTTP://nas.lan"));
    }

    #[test]
    fn a_redacted_error_has_no_address() {
        let url = format!("http://127.0.0.1:{}/secret-token-xyz", closed_port());
        let fail = || Client::builder().no_proxy().build().unwrap().get(&url).send().unwrap_err();
        assert!(fail().to_string().contains("secret-token-xyz"), "reqwest adds it");
        let text = redacted(fail());
        assert!(!text.is_empty() && !text.contains("secret-token-xyz") && !text.contains("127.0.0.1"), "{text}");
    }

    #[test]
    fn the_switch_blocks_and_unblocks() {
        set_offline(true);
        assert_eq!(allowed(), Err(REFUSED.to_string()));
        set_offline(false);
        assert!(allowed().is_ok());
    }
}
