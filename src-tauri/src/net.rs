// Copyright (c) 2026 AxthrowA. All rights reserved.
//! One switch for everything that leaves this PC (Settings → General →
//! "What leaves this PC"). Every outgoing request goes through one of five
//! places, and each asks `allowed()` first: the update check and download
//! (`updater`), product pictures from makers' sites (`images`), phone alerts
//! (`push`), the smart-plug webhook (`webhook`) and device reports
//! (`report`). The local API only listens on 127.0.0.1 and is not affected.

use std::sync::atomic::{AtomicBool, Ordering};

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

#[cfg(test)]
mod tests {
    #[test]
    fn the_switch_blocks_and_unblocks() {
        super::set_offline(true);
        assert_eq!(super::allowed(), Err(super::REFUSED.to_string()));
        super::set_offline(false);
        assert!(super::allowed().is_ok());
    }
}
