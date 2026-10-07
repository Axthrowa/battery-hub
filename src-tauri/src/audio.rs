// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Switching Windows' default audio output to a headset when it comes on,
//! and back to what was playing before when it goes off. Off by default.
//!
//! Listing outputs uses the documented `IMMDeviceEnumerator`. Windows has no
//! documented way to *set* the default output, so this uses `IPolicyConfig`,
//! the undocumented interface that SoundSwitch and EarTrumpet also use. If a
//! Windows update ever breaks it, the switch fails, the reason is logged, and
//! nothing else is affected.
//!
//! The headset's output is found by name: every word that tells its model
//! apart must appear in the output's name. Settings can name the output for a
//! headset outright when the names do not line up.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::devices::{DeviceKind, DeviceSnapshot};
use crate::history::charge_history_key;
use crate::{devices, LockExt, Shared};

/// Polls a headset must be missing before its output is given back: a single
/// missed reading is a radio hiccup, not the headset switching off.
const GONE_AFTER: u32 = 2;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Output {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) default: bool,
}

/// Settings → device → Audio output.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct AudioSettings {
    pub(crate) enabled: bool,
    /// Output id by headset history key, where the user picked one.
    pub(crate) overrides: HashMap<String, String>,
}

/// Words that do not tell one product from another. ("Pro" does: it is
/// what separates a BlackShark V2 Pro from a BlackShark V2 HyperSpeed.)
const GENERIC: &[&str] = &[
    "wireless", "headset", "headphones", "headphone", "gaming", "audio", "device", "usb", "the", "and", "for",
    "with", "speakers", "speaker", "earphone", "stereo", "hands", "free",
];

fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// The initials of a word joined from capitalised parts ("HyperSpeed" →
/// "hs"), which Windows uses to shorten output names.
fn initials(word: &str) -> Option<String> {
    let capitals: String = word.chars().filter(|c| c.is_uppercase()).collect();
    (capitals.chars().count() >= 2 && word.chars().next().is_some_and(char::is_uppercase))
        .then(|| capitals.to_lowercase())
}

/// The output that is this headset, by name; `None` when no output names
/// every distinctive word of the model (in full or by its initials), rather
/// than a guess. Windows calls a BlackShark V2 HyperSpeed's output
/// "Razer BlackShark V2 HS 2.4", which is what the initials are for.
pub(crate) fn match_output<'a>(headset: &str, brand: &str, outputs: &'a [Output]) -> Option<&'a Output> {
    let brand = words(brand);
    let model: Vec<(String, Option<String>)> = headset
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| (w.to_lowercase(), initials(w)))
        .filter(|(w, _)| !GENERIC.contains(&w.as_str()) && !brand.contains(w))
        .collect();
    if model.is_empty() {
        return None;
    }
    outputs
        .iter()
        .filter(|output| {
            let name = words(&output.name);
            model
                .iter()
                .all(|(w, short)| name.contains(w) || short.as_ref().is_some_and(|s| name.contains(s)))
        })
        .min_by_key(|output| output.name.len())
}

/// What the poll should do about audio, if anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Action {
    SwitchTo { key: String, output: String },
    Restore { output: String },
}

struct Active {
    key: String,
    output: String,
    previous: String,
}

/// Which headsets were on last time, and the switch made for one of them.
#[derive(Default)]
pub(crate) struct AudioSwitch {
    pub(crate) settings: AudioSettings,
    on: HashSet<String>,
    missing: HashMap<String, u32>,
    active: Option<Active>,
}

impl AudioSwitch {
    /// Note which headsets answer now. Returns the key of a headset that has
    /// just come on, and whether the switched one has now been gone long
    /// enough to give its output back.
    pub(crate) fn observe(&mut self, answering: &[String]) -> (Option<String>, bool) {
        let now: HashSet<String> = answering.iter().cloned().collect();
        let arrived = answering.iter().find(|key| !self.on.contains(*key)).cloned();
        for key in &self.on {
            if !now.contains(key) {
                *self.missing.entry(key.clone()).or_default() += 1;
            }
        }
        for key in &now {
            self.missing.remove(key);
        }
        let gone = self.active.as_ref().is_some_and(|active| {
            !now.contains(&active.key) && self.missing.get(&active.key).copied().unwrap_or(0) >= GONE_AFTER
        });
        // A headset counts as off once it has been missing long enough.
        self.on.retain(|key| now.contains(key) || self.missing.get(key).copied().unwrap_or(0) < GONE_AFTER);
        self.on.extend(now);
        (arrived, gone)
    }

    /// Decide, given the outputs and the current default, after `observe`.
    pub(crate) fn decide(
        &mut self,
        arrived: Option<(String, String)>,
        gone: bool,
        current_default: &str,
        outputs: &[Output],
    ) -> Option<Action> {
        if gone {
            let active = self.active.take()?;
            // Only give it back if the user has not chosen something else
            // meanwhile, and if what was playing before still exists.
            let untouched = current_default == active.output;
            let previous_exists = outputs.iter().any(|o| o.id == active.previous);
            return (untouched && previous_exists).then_some(Action::Restore { output: active.previous });
        }
        let (key, output) = arrived?;
        if self.active.is_some() || output == current_default {
            return None;
        }
        self.active = Some(Active {
            key: key.clone(),
            output: output.clone(),
            previous: current_default.to_string(),
        });
        Some(Action::SwitchTo { key, output })
    }
}

// The vtable mirrors the Windows interface, names and order both.
#[cfg(windows)]
#[allow(non_snake_case)]
mod win {
    use super::Output;
    use windows::core::{interface, IUnknown, IUnknown_Vtbl, GUID, HRESULT, PCWSTR, PWSTR};
    use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
    use windows::Win32::Media::Audio::{
        eCommunications, eConsole, eMultimedia, eRender, ERole, IMMDeviceEnumerator, MMDeviceEnumerator,
        DEVICE_STATE_ACTIVE,
    };
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED, STGM_READ};

    #[interface("f8679f50-850a-41cf-9c72-430f290290c8")]
    unsafe trait IPolicyConfig: IUnknown {
        fn GetMixFormat(&self, device: PCWSTR, format: *mut *mut core::ffi::c_void) -> HRESULT;
        fn GetDeviceFormat(&self, device: PCWSTR, default: i32, format: *mut *mut core::ffi::c_void) -> HRESULT;
        fn ResetDeviceFormat(&self, device: PCWSTR) -> HRESULT;
        fn SetDeviceFormat(&self, device: PCWSTR, endpoint: *mut core::ffi::c_void, mix: *mut core::ffi::c_void) -> HRESULT;
        fn GetProcessingPeriod(&self, device: PCWSTR, default: i32, period: *mut i64, minimum: *mut i64) -> HRESULT;
        fn SetProcessingPeriod(&self, device: PCWSTR, period: *mut i64) -> HRESULT;
        fn GetShareMode(&self, device: PCWSTR, mode: *mut core::ffi::c_void) -> HRESULT;
        fn SetShareMode(&self, device: PCWSTR, mode: *mut core::ffi::c_void) -> HRESULT;
        fn GetPropertyValue(&self, device: PCWSTR, key: *const core::ffi::c_void, value: *mut core::ffi::c_void) -> HRESULT;
        fn SetPropertyValue(&self, device: PCWSTR, key: *const core::ffi::c_void, value: *mut core::ffi::c_void) -> HRESULT;
        fn SetDefaultEndpoint(&self, device: PCWSTR, role: ERole) -> HRESULT;
        fn SetEndpointVisibility(&self, device: PCWSTR, visible: i32) -> HRESULT;
    }

    const CLSID_POLICY_CONFIG_CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

    fn com() {
        // Already initialised on this thread (or in the other mode) is fine.
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    }

    fn take(text: PWSTR) -> String {
        let value = unsafe { text.to_string() }.unwrap_or_default();
        unsafe { CoTaskMemFree(Some(text.0 as *const _)) };
        value
    }

    pub(super) fn outputs() -> Result<Vec<Output>, String> {
        com();
        let enumerator: IMMDeviceEnumerator =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.map_err(|e| e.to_string())?;
        let default = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }
            .and_then(|device| unsafe { device.GetId() })
            .map(take)
            .unwrap_or_default();
        let all = unsafe { enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) }.map_err(|e| e.to_string())?;
        let count = unsafe { all.GetCount() }.map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for index in 0..count {
            let Ok(device) = (unsafe { all.Item(index) }) else {
                continue;
            };
            let Ok(id) = (unsafe { device.GetId() }).map(take) else {
                continue;
            };
            let name = unsafe { device.OpenPropertyStore(STGM_READ) }
                .and_then(|store| unsafe { store.GetValue(&PKEY_Device_FriendlyName) })
                .map(|value| value.to_string())
                .unwrap_or_default();
            out.push(Output { default: id == default, id, name });
        }
        Ok(out)
    }

    pub(super) fn set_default(id: &str) -> Result<(), String> {
        com();
        let policy: IPolicyConfig =
            unsafe { CoCreateInstance(&CLSID_POLICY_CONFIG_CLIENT, None, CLSCTX_ALL) }.map_err(|e| e.to_string())?;
        let wide: Vec<u16> = id.encode_utf16().chain(std::iter::once(0)).collect();
        for role in [eConsole, eMultimedia, eCommunications] {
            unsafe { policy.SetDefaultEndpoint(PCWSTR(wide.as_ptr()), role) }
                .ok()
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

#[cfg(windows)]
pub(crate) fn outputs() -> Result<Vec<Output>, String> {
    win::outputs()
}

#[cfg(not(windows))]
pub(crate) fn outputs() -> Result<Vec<Output>, String> {
    Err("Audio switching needs Windows.".into())
}

#[cfg(windows)]
fn set_default(id: &str) -> Result<(), String> {
    win::set_default(id)
}

#[cfg(not(windows))]
fn set_default(_id: &str) -> Result<(), String> {
    Err("Audio switching needs Windows.".into())
}

/// After each poll: switch to a headset that has just come on, or give the
/// output back once it has gone. Windows is only asked when one of those
/// happens, so a quiet poll costs nothing.
pub(crate) fn apply(shared: &Shared, snapshot: &DeviceSnapshot) {
    let mut audio = shared.audio.locked();
    if !audio.settings.enabled {
        return;
    }
    let headsets: Vec<(String, String, String)> = snapshot
        .devices
        .iter()
        .filter(|d| d.ok && d.kind == DeviceKind::Headset)
        .map(|d| {
            let name = if d.model.trim().is_empty() { d.product.clone() } else { d.model.clone() };
            (charge_history_key(d, &snapshot.devices), name, d.brand_label.clone())
        })
        .collect();
    let keys: Vec<String> = headsets.iter().map(|(key, _, _)| key.clone()).collect();
    let (arrived, gone) = audio.observe(&keys);
    if arrived.is_none() && !gone {
        return;
    }
    let outputs = match outputs() {
        Ok(found) => found,
        Err(err) => {
            devices::diagnostics::emit_line(&format!("[audio] outputs unavailable: {err}"));
            return;
        }
    };
    let current = outputs.iter().find(|o| o.default).map(|o| o.id.clone()).unwrap_or_default();
    let arrived = arrived.and_then(|key| {
        let (_, name, brand) = headsets.iter().find(|(k, _, _)| *k == key)?;
        let output = audio
            .settings
            .overrides
            .get(&key)
            .filter(|id| outputs.iter().any(|o| &o.id == *id))
            .cloned()
            .or_else(|| match_output(name, brand, &outputs).map(|o| o.id.clone()))?;
        Some((key, output))
    });
    if let Some(action) = audio.decide(arrived, gone, &current, &outputs) {
        let (id, what) = match &action {
            Action::SwitchTo { output, .. } => (output.clone(), "headset"),
            Action::Restore { output } => (output.clone(), "previous output"),
        };
        match set_default(&id) {
            Ok(()) => devices::diagnostics::emit_line(&format!("[audio] switched to the {what}")),
            Err(err) => devices::diagnostics::emit_line(&format!("[audio] switch failed: {err}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output(id: &str, name: &str, default: bool) -> Output {
        Output { id: id.into(), name: name.into(), default }
    }

    #[test]
    fn the_headset_output_is_found_by_its_model_words() {
        let outputs = [
            output("spk", "Speakers (Realtek(R) Audio)", true),
            output("bs", "Headphones (Razer BlackShark V2 HyperSpeed)", false),
            output("bs-chat", "Headset Earphone (Razer BlackShark V2 HyperSpeed Chat)", false),
        ];
        let found = match_output("Razer BlackShark V2 HyperSpeed", "Razer", &outputs).unwrap();
        assert_eq!(found.id, "bs", "the plain output, not the chat one");
        // As Windows really names it on a Turkish machine.
        let real = [output("hs", "Hoparlör (Razer BlackShark V2 HS 2.4)", false)];
        assert!(match_output("Razer BlackShark V2 HyperSpeed", "Razer", &real).is_some());
        assert_eq!(initials("HyperSpeed").as_deref(), Some("hs"));
        assert_eq!(initials("V2"), None);
        // Without the brand in the output's name it still matches.
        let short = [output("x", "Speakers (BlackShark V2 HyperSpeed)", false)];
        assert!(match_output("Razer BlackShark V2 HyperSpeed", "Razer", &short).is_some());
        // A different model is not this headset; a generic name matches nothing.
        assert!(match_output("Razer BlackShark V2 Pro", "Razer", &outputs).is_none());
        assert!(match_output("Wireless Gaming Headset", "Generic", &outputs).is_none());
    }

    #[test]
    fn it_switches_once_on_arrival_and_gives_back_after_two_misses() {
        let outputs = [output("spk", "Speakers", true), output("hs", "Headset", false)];
        let mut audio = AudioSwitch::default();
        let key = "model:razer:blackshark".to_string();

        let (arrived, gone) = audio.observe(std::slice::from_ref(&key));
        assert_eq!(arrived.as_deref(), Some(key.as_str()));
        let action = audio.decide(Some((key.clone(), "hs".into())), gone, "spk", &outputs);
        assert_eq!(action, Some(Action::SwitchTo { key: key.clone(), output: "hs".into() }));

        // Still on: nothing new, even if the user moved the output elsewhere.
        assert_eq!(audio.observe(std::slice::from_ref(&key)), (None, false));

        // One missed poll is a hiccup; two mean it is off.
        assert_eq!(audio.observe(&[]), (None, false));
        let (arrived, gone) = audio.observe(&[]);
        assert!(arrived.is_none() && gone);
        assert_eq!(audio.decide(None, gone, "hs", &outputs), Some(Action::Restore { output: "spk".into() }));
    }

    #[test]
    fn a_choice_the_user_made_meanwhile_is_left_alone() {
        let outputs = [output("spk", "Speakers", false), output("hs", "Headset", false), output("tv", "TV", true)];
        let mut audio = AudioSwitch::default();
        let key = "k".to_string();
        audio.observe(std::slice::from_ref(&key));
        audio.decide(Some((key.clone(), "hs".into())), false, "spk", &outputs);
        audio.observe(&[]);
        let (_, gone) = audio.observe(&[]);
        // The user moved to the TV while the headset was on: stay on the TV.
        assert_eq!(audio.decide(None, gone, "tv", &outputs), None);
    }

    #[test]
    fn already_the_default_or_a_second_headset_changes_nothing() {
        let outputs = [output("hs", "Headset", true), output("hs2", "Other", false)];
        let mut audio = AudioSwitch::default();
        audio.observe(&["a".to_string()]);
        assert_eq!(audio.decide(Some(("a".into(), "hs".into())), false, "hs", &outputs), None);
        audio.observe(&["a".to_string(), "b".to_string()]);
        assert_eq!(audio.decide(Some(("b".into(), "hs2".into())), false, "hs", &outputs), Some(Action::SwitchTo { key: "b".into(), output: "hs2".into() }));
        audio.observe(&["a".to_string(), "b".to_string(), "c".to_string()]);
        assert_eq!(audio.decide(Some(("c".into(), "hs".into())), false, "hs2", &outputs), None, "one switch at a time");
    }

    /// `cargo test audio_outputs_live -- --ignored --nocapture`: lists this
    /// machine's outputs and what a Razer BlackShark V2 HyperSpeed matches.
    /// Read-only: the default output is not changed.
    #[test]
    #[ignore]
    fn audio_outputs_live() {
        let found = outputs().unwrap();
        for o in &found {
            println!("{} {}", if o.default { "*" } else { " " }, o.name);
        }
        let matched = match_output("Razer BlackShark V2 HyperSpeed", "Razer", &found);
        println!("BlackShark V2 HyperSpeed -> {:?}", matched.map(|o| &o.name));
    }

    #[test]
    fn settings_are_off_unless_turned_on() {
        let settings: AudioSettings = serde_json::from_str("{}").unwrap();
        assert!(!settings.enabled);
    }
}
