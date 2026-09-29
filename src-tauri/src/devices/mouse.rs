// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Sensor settings shared by every mouse that exposes them, whatever the
//! vendor protocol underneath.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MouseConfig {
    /// Names the mouse to `set_mouse_setting`, e.g. `ajazz:5007`.
    pub target: String,
    /// DPI currently in effect.
    pub dpi: Option<u16>,
    /// Active stage, for mice that keep a stage table (Ajazz).
    pub stage: Option<u8>,
    /// One value per stage slot; `0` marks a slot that is switched off.
    pub stages: Vec<u16>,
    /// Accepted DPI values as `[from, to, step]` runs.
    pub dpi_ranges: Vec<[u16; 3]>,
    pub polling_hz: Option<u16>,
    pub polling_choices: Vec<u16>,
    /// The mouse does not store these itself; Battery Hub re-applies them.
    pub volatile: bool,
    /// Writing has been proven on this vendor's hardware, not only built
    /// from its documented protocol.
    pub verified: bool,
}

/// What the user asked to change; absent fields stay as they are.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MouseChange {
    pub dpi: Option<u16>,
    pub stage: Option<u8>,
    pub polling_hz: Option<u16>,
}

impl MouseChange {
    pub fn is_empty(&self) -> bool {
        self.dpi.is_none() && self.stage.is_none() && self.polling_hz.is_none()
    }
}

pub fn dpi_allowed(ranges: &[[u16; 3]], dpi: u16) -> bool {
    ranges.iter().any(|&[from, to, step]| {
        (from..=to).contains(&dpi) && step != 0 && (dpi - from).is_multiple_of(step)
    })
}

/// Fold an explicit list of values into evenly stepped runs, so a mouse that
/// accepts every value from 100 to 44 000 does not ship 1 500 numbers to the
/// window on every poll.
pub fn compress(values: &[u16]) -> Vec<[u16; 3]> {
    let mut runs: Vec<[u16; 3]> = Vec::new();
    for &value in values {
        if let Some(run) = runs.last_mut() {
            let [from, to, step] = *run;
            if value > to {
                let gap = value - to;
                if to == from {
                    *run = [from, value, gap];
                    continue;
                }
                if gap == step {
                    run[1] = value;
                    continue;
                }
            }
        }
        runs.push([value, value, 0]);
    }
    for run in &mut runs {
        if run[2] == 0 {
            run[2] = 1;
        }
    }
    runs
}

pub fn validate(config: &MouseConfig, change: &MouseChange) -> Result<(), String> {
    if change.is_empty() {
        return Err("nothing to change".into());
    }
    if let Some(dpi) = change.dpi {
        if !dpi_allowed(&config.dpi_ranges, dpi) {
            return Err(format!("{dpi} DPI is not supported by this mouse"));
        }
    }
    if let Some(hz) = change.polling_hz {
        if !config.polling_choices.contains(&hz) {
            return Err(format!("{hz} Hz is not supported by this mouse"));
        }
    }
    if let Some(stage) = change.stage {
        if config.stages.is_empty() {
            return Err("this mouse has no DPI stages".into());
        }
        let enabled = config.stages.get(usize::from(stage)).is_some_and(|dpi| *dpi != 0);
        if !enabled && change.dpi.is_none() {
            return Err(format!("stage {} is switched off", stage + 1));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compress_folds_stepped_runs() {
        let values = [100, 101, 102, 104, 106, 108, 110, 120, 130];
        assert_eq!(compress(&values), vec![[100, 102, 1], [104, 110, 2], [120, 130, 10]]);
    }

    #[test]
    fn compress_keeps_lone_values() {
        assert_eq!(compress(&[400]), vec![[400, 400, 1]]);
        assert_eq!(compress(&[]), Vec::<[u16; 3]>::new());
    }

    #[test]
    fn dpi_allowed_respects_steps() {
        let ranges = [[50, 10_000, 50], [10_100, 42_000, 100]];
        assert!(dpi_allowed(&ranges, 1600));
        assert!(!dpi_allowed(&ranges, 1625));
        assert!(dpi_allowed(&ranges, 42_000));
        assert!(!dpi_allowed(&ranges, 10_050));
        assert!(!dpi_allowed(&ranges, 45_000));
    }

    fn config() -> MouseConfig {
        MouseConfig {
            target: "ajazz:5007".into(),
            dpi: Some(1600),
            stage: Some(2),
            stages: vec![800, 1200, 1600, 1950, 0, 0, 0, 0],
            dpi_ranges: vec![[50, 42_000, 50]],
            polling_hz: Some(1000),
            polling_choices: vec![125, 250, 500, 1000],
            volatile: false,
            verified: true,
        }
    }

    #[test]
    fn validate_refuses_what_the_mouse_cannot_do() {
        let c = config();
        assert!(validate(&c, &MouseChange::default()).is_err());
        assert!(validate(&c, &MouseChange { polling_hz: Some(8000), ..Default::default() }).is_err());
        assert!(validate(&c, &MouseChange { dpi: Some(1625), ..Default::default() }).is_err());
        assert!(validate(&c, &MouseChange { stage: Some(5), ..Default::default() }).is_err());
        assert!(validate(&c, &MouseChange { stage: Some(5), dpi: Some(3200), ..Default::default() }).is_ok());
        assert!(validate(&c, &MouseChange { stage: Some(0), ..Default::default() }).is_ok());
        assert!(validate(&c, &MouseChange { polling_hz: Some(500), dpi: Some(2400), ..Default::default() }).is_ok());
    }
}
