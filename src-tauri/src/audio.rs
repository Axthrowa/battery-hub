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
    /// Where the sound goes when a headset goes off, if that output is on
    /// then; otherwise back to the one before.
    pub(crate) fallback: Option<String>,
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
    /// Name and brand of each headset seen, to find its output once it is gone.
    seen: HashMap<String, (String, String)>,
}

impl AudioSwitch {
    /// One poll: what to do about the sound, given the headsets that answer
    /// (history key, name, brand). `outputs` is only asked when one came or went.
    fn step(&mut self, headsets: &[(String, String, String)], outputs: impl FnOnce() -> Result<Vec<Output>, String>) -> Option<Action> {
        let keys: Vec<String> = headsets.iter().map(|(key, _, _)| key.clone()).collect();
        for (key, name, brand) in headsets {
            self.seen.insert(key.clone(), (name.clone(), brand.clone()));
        }
        let (arrived, gone) = self.observe(&keys);
        if arrived.is_empty() && gone.is_empty() {
            return None;
        }
        let outputs = match outputs() {
            Ok(found) => found,
            Err(err) => {
                devices::diagnostics::emit_line(&format!("[audio] outputs unavailable: {err}"));
                // Both are reported again at the next poll.
                self.on.retain(|key| !arrived.contains(key));
                self.on.extend(gone);
                return None;
            }
        };
        let current = outputs.iter().find(|o| o.default).map(|o| o.id.clone()).unwrap_or_default();
        let output_of = |audio: &AudioSwitch, key: &str| {
            let (name, brand) = audio.seen.get(key)?;
            audio
                .settings
                .overrides
                .get(key)
                .filter(|id| outputs.iter().any(|o| &o.id == *id))
                .cloned()
                .or_else(|| match_output(name, brand, &outputs).map(|o| o.id.clone()))
        };
        let mut found = None;
        for key in arrived {
            match output_of(self, &key) {
                Some(output) => found = found.or(Some((key, output))),
                // Windows makes a Bluetooth headset's output a moment after the
                // headset answers: it counts as just come on until there is one.
                None => {
                    self.on.remove(&key);
                }
            }
        }
        let left: Vec<String> = gone.iter().filter_map(|key| output_of(self, key)).collect();
        // The sound of a headset that went goes to one that is still on.
        if found.is_none() && self.was_playing(&gone, &left, &current, &outputs) {
            found = keys.iter().find_map(|key| Some((key.clone(), output_of(self, key)?)));
        }
        self.decide(found, &gone, &left, &current, &outputs)
    }

    /// Note which headsets answer now. Returns the keys of those that have
    /// just come on, and of those now gone long enough to count as off.
    pub(crate) fn observe(&mut self, answering: &[String]) -> (Vec<String>, Vec<String>) {
        let now: HashSet<String> = answering.iter().cloned().collect();
        let arrived = answering.iter().filter(|key| !self.on.contains(*key)).cloned().collect();
        for key in &self.on {
            if !now.contains(key) {
                *self.missing.entry(key.clone()).or_default() += 1;
            }
        }
        for key in &now {
            self.missing.remove(key);
        }
        // A headset counts as off once it has been missing long enough.
        let gone: Vec<String> = self
            .on
            .iter()
            .filter(|key| !now.contains(*key) && self.missing.get(*key).copied().unwrap_or(0) >= GONE_AFTER)
            .cloned()
            .collect();
        self.on.retain(|key| !gone.contains(key));
        self.on.extend(now);
        (arrived, gone)
    }

    /// Whether the sound is still on a headset in `gone`, or its output vanished
    /// with it and Windows picked one. Anything else is the user's own choice.
    fn was_playing(&self, gone: &[String], left: &[String], current_default: &str, outputs: &[Output]) -> bool {
        left.iter().any(|id| id == current_default)
            || self.active.as_ref().is_some_and(|active| {
                gone.contains(&active.key)
                    && (active.output == current_default || !outputs.iter().any(|o| o.id == active.output))
            })
    }

    /// Decide, given the outputs and the current default, after `observe`.
    /// `left` is the output of each headset in `gone`, where one is known.
    pub(crate) fn decide(
        &mut self,
        arrived: Option<(String, String)>,
        gone: &[String],
        left: &[String],
        current_default: &str,
        outputs: &[Output],
    ) -> Option<Action> {
        let ours = self.was_playing(gone, left, current_default, outputs);
        let exists = |id: &str| outputs.iter().any(|o| o.id == id);
        // What played before the headset that went.
        let before = self
            .active
            .take_if(|active| gone.contains(&active.key))
            .map(|active| active.previous)
            .filter(|id| ours && exists(id));
        let Some((key, output)) = arrived else {
            if !ours {
                return None;
            }
            let fallback = self.settings.fallback.clone().filter(|id| exists(id));
            let output = fallback.or(before)?;
            return (output != current_default).then_some(Action::Restore { output });
        };
        // Windows may have moved the sound there itself: what played before is kept.
        if self.active.is_some() || (output == current_default && before.is_none()) {
            return None;
        }
        self.active = Some(Active {
            key: key.clone(),
            output: output.clone(),
            previous: before.unwrap_or_else(|| current_default.to_string()),
        });
        (output != current_default).then_some(Action::SwitchTo { key, output })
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
        // SAFETY: no pointer arguments; a second call on this thread just returns S_FALSE.
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    }

    fn take(text: PWSTR) -> String {
        // SAFETY: `text` is the NUL-terminated PWSTR the COM call just returned; it is read here and freed once below.
        let value = unsafe { text.to_string() }.unwrap_or_default();
        // SAFETY: `text` was allocated by COM for us and is not used after this free.
        unsafe { CoTaskMemFree(Some(text.0 as *const _)) };
        value
    }

    pub(super) fn outputs() -> Result<Vec<Output>, String> {
        com();
        let enumerator: IMMDeviceEnumerator =
            // SAFETY: COM is initialised on this thread (`com_init`); the result is an owned windows-rs interface.
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.map_err(|e| e.to_string())?;
        // SAFETY: `enumerator` is a live IMMDeviceEnumerator; the out-parameter is managed by windows-rs.
        let default = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }
            // SAFETY: `device` is the live IMMDevice just returned.
            .and_then(|device| unsafe { device.GetId() })
            .map(take)
            .unwrap_or_default();
        // SAFETY: `enumerator` is a live IMMDeviceEnumerator.
        let all = unsafe { enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) }.map_err(|e| e.to_string())?;
        // SAFETY: `all` is the live collection just returned.
        let count = unsafe { all.GetCount() }.map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for index in 0..count {
            // SAFETY: `index` is below `count`, which the collection reported.
            let Ok(device) = (unsafe { all.Item(index) }) else {
                continue;
            };
            // SAFETY: `device` is the live IMMDevice just returned.
            let Ok(id) = (unsafe { device.GetId() }).map(take) else {
                continue;
            };
            // SAFETY: `device` is live; the store is read-only (STGM_READ).
            let name = unsafe { device.OpenPropertyStore(STGM_READ) }
                // SAFETY: `store` is the live property store just opened.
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
            // SAFETY: COM is initialised on this thread; IPolicyConfig matches the interface the class implements.
            unsafe { CoCreateInstance(&CLSID_POLICY_CONFIG_CLIENT, None, CLSCTX_ALL) }.map_err(|e| e.to_string())?;
        let wide: Vec<u16> = id.encode_utf16().chain(std::iter::once(0)).collect();
        for role in [eConsole, eMultimedia, eCommunications] {
            // SAFETY: `wide` is NUL-terminated and outlives the call.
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
/// output back once it has gone.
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
    if let Some(action) = audio.step(&headsets, outputs) {
        let (id, what) = match &action {
            Action::SwitchTo { output, .. } => (output.clone(), "headset"),
            Action::Restore { output } if audio.settings.fallback.as_ref() == Some(output) => (output.clone(), "chosen output"),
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
        assert_eq!(arrived, std::slice::from_ref(&key));
        let action = audio.decide(Some((key.clone(), "hs".into())), &gone, &[], "spk", &outputs);
        assert_eq!(action, Some(Action::SwitchTo { key: key.clone(), output: "hs".into() }));

        // Still on: nothing new, even if the user moved the output elsewhere.
        assert_eq!(audio.observe(std::slice::from_ref(&key)), (vec![], vec![]));

        // One missed poll is a hiccup; two mean it is off.
        assert_eq!(audio.observe(&[]), (vec![], vec![]));
        let (arrived, gone) = audio.observe(&[]);
        assert!(arrived.is_empty());
        assert_eq!(gone, vec![key.clone()]);
        assert_eq!(audio.decide(None, &gone, &["hs".into()], "hs", &outputs), Some(Action::Restore { output: "spk".into() }));
        // Reported once, not on every later poll.
        assert_eq!(audio.observe(&[]), (vec![], vec![]));
    }

    #[test]
    fn a_headset_whose_output_comes_late_still_gets_the_sound() {
        let headset = |key: &str, name: &str| (key.to_string(), name.to_string(), String::new());
        let (late, unknown) = (headset("k", "Studio Buds"), headset("u", "Wireless Headset"));
        let speakers = output("spk", "Speakers", true);
        let buds = output("hs", "Headphones (Studio Buds)", false);
        let mut audio = AudioSwitch::default();
        let mut poll = |headsets: &[(String, String, String)], outputs| audio.step(headsets, move || outputs);

        assert_eq!(poll(&[unknown.clone(), late.clone()], Ok(vec![speakers.clone()])), None, "no output yet");
        assert_eq!(poll(&[unknown.clone(), late.clone()], Err("busy".into())), None);
        let switch = Some(Action::SwitchTo { key: "k".into(), output: "hs".into() });
        let both = || Ok(vec![speakers.clone(), buds.clone()]);
        assert_eq!(poll(&[unknown.clone(), late.clone()], both()), switch, "also behind one that has none");
        // Switched once: the user may move the sound elsewhere after that.
        assert_eq!(poll(&[unknown.clone(), late], both()), None);

        // Gone while Windows did not answer: given back at the next poll.
        let playing = || Ok(vec![output("spk", "Speakers", false), output("hs", "Headphones (Studio Buds)", true)]);
        assert_eq!(poll(&[], playing()), None);
        assert_eq!(poll(&[], Err("busy".into())), None);
        assert_eq!(poll(&[], playing()), Some(Action::Restore { output: "spk".into() }));
    }

    #[test]
    fn the_sound_follows_a_swap_to_another_headset() {
        let headset = |key: &str, name: &str| (key.to_string(), name.to_string(), String::new());
        let (a, b) = (headset("a", "Alpha"), headset("b", "Bravo"));
        let outputs = |playing: &str| {
            let list = ["spk", "alpha", "bravo"].map(|id| output(id, id, id == playing)).to_vec();
            move || Ok(list)
        };
        let to_b = Some(Action::SwitchTo { key: "b".into(), output: "bravo".into() });
        let to_speakers = Some(Action::Restore { output: "spk".into() });

        // B comes on before A counts as off, in the same poll, or was on all along.
        for before in [vec![vec![b.clone()]], vec![vec![]], vec![vec![a.clone(), b.clone()], vec![b.clone()]]] {
            let mut audio = AudioSwitch::default();
            assert!(audio.step(std::slice::from_ref(&a), outputs("spk")).is_some());
            for poll in &before {
                assert_eq!(audio.step(poll, outputs("alpha")), None, "{before:?}");
            }
            assert_eq!(audio.step(std::slice::from_ref(&b), outputs("alpha")), to_b, "{before:?}");
            // B goes off: back to what played before A.
            assert_eq!(audio.step(&[], outputs("bravo")), None);
            assert_eq!(audio.step(&[], outputs("bravo")), to_speakers, "{before:?}");
        }

        // The user had moved the sound: a headset that stays on does not take it.
        let mut audio = AudioSwitch::default();
        audio.step(std::slice::from_ref(&a), outputs("spk"));
        audio.step(std::slice::from_ref(&b), outputs("spk"));
        assert_eq!(audio.step(std::slice::from_ref(&b), outputs("spk")), None);
    }

    #[test]
    fn a_choice_the_user_made_meanwhile_is_left_alone() {
        let outputs = [output("spk", "Speakers", false), output("hs", "Headset", false), output("tv", "TV", true)];
        let mut audio = AudioSwitch::default();
        audio.settings.fallback = Some("spk".into());
        let key = "k".to_string();
        audio.observe(std::slice::from_ref(&key));
        audio.decide(Some((key.clone(), "hs".into())), &[], &[], "spk", &outputs);
        audio.observe(&[]);
        let (_, gone) = audio.observe(&[]);
        // The user moved to the TV while the headset was on: stay on the TV.
        assert_eq!(audio.decide(None, &gone, &["hs".into()], "tv", &outputs), None);
    }

    #[test]
    fn going_off_prefers_the_chosen_output_while_it_is_on() {
        let speaker = output("sc", "Hoparlör (soundcore Select 4 Go)", false);
        let mut audio = AudioSwitch::default();
        audio.settings.fallback = Some("sc".into());
        let key = "k".to_string();

        // The headset was already the default when the app started: no switch
        // was made, but its going off still moves the sound to the speaker.
        let outputs = [output("spk", "Speakers", false), output("hs", "Headset", true), speaker.clone()];
        let (arrived, gone) = audio.observe(std::slice::from_ref(&key));
        assert_eq!(audio.decide(arrived.first().map(|k| (k.clone(), "hs".into())), &gone, &[], "hs", &outputs), None);
        audio.observe(&[]);
        let (_, gone) = audio.observe(&[]);
        assert_eq!(audio.decide(None, &gone, &["hs".into()], "hs", &outputs), Some(Action::Restore { output: "sc".into() }));

        // Speaker off (its output is gone too): back to what played before.
        let outputs = [output("spk", "Speakers", false), output("hs", "Headset", false)];
        audio.observe(std::slice::from_ref(&key));
        audio.decide(Some((key.clone(), "hs".into())), &[], &[], "spk", &outputs);
        audio.observe(&[]);
        let (_, gone) = audio.observe(&[]);
        assert_eq!(audio.decide(None, &gone, &["hs".into()], "hs", &outputs), Some(Action::Restore { output: "spk".into() }));

        // A Bluetooth headset's output vanishes with it and Windows picks one:
        // still ours to correct, since this app had switched to it.
        let outputs = [output("spk", "Speakers", true), speaker];
        audio.observe(std::slice::from_ref(&key));
        audio.decide(Some((key.clone(), "hs".into())), &[], &[], "spk", &outputs);
        audio.observe(&[]);
        let (_, gone) = audio.observe(&[]);
        assert_eq!(audio.decide(None, &gone, &[], "spk", &outputs), Some(Action::Restore { output: "sc".into() }));
    }

    #[test]
    fn a_headset_that_was_not_playing_changes_nothing_when_it_goes() {
        let outputs = [output("spk", "Speakers", true), output("hs", "Headset", false), output("sc", "Speaker", false)];
        let mut audio = AudioSwitch::default();
        audio.settings.fallback = Some("sc".into());
        audio.observe(&["k".to_string()]);
        audio.observe(&[]);
        let (_, gone) = audio.observe(&[]);
        assert_eq!(audio.decide(None, &gone, &["hs".into()], "spk", &outputs), None);
    }

    #[test]
    fn already_the_default_or_a_second_headset_changes_nothing() {
        let outputs = [output("hs", "Headset", true), output("hs2", "Other", false)];
        let mut audio = AudioSwitch::default();
        audio.observe(&["a".to_string()]);
        assert_eq!(audio.decide(Some(("a".into(), "hs".into())), &[], &[], "hs", &outputs), None);
        audio.observe(&["a".to_string(), "b".to_string()]);
        assert_eq!(audio.decide(Some(("b".into(), "hs2".into())), &[], &[], "hs", &outputs), Some(Action::SwitchTo { key: "b".into(), output: "hs2".into() }));
        audio.observe(&["a".to_string(), "b".to_string(), "c".to_string()]);
        assert_eq!(audio.decide(Some(("c".into(), "hs".into())), &[], &[], "hs2", &outputs), None, "one switch at a time");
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
