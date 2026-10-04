// Copyright (c) 2026 AxthrowA. All rights reserved.
//! A percentage for a device that only reports steps.
//!
//! A soundcore Select 4 Go says "5 of 5" from about 80 % to full, so the bare
//! step reads as 100 % for hours. The gauge keeps a running estimate inside
//! the step: a step reached on the way up starts at its bottom, one reached on
//! the way down at its top, and between reads the estimate moves with the
//! time the device was on — up while charging, down while not — at the rate
//! the device has been seen to go through a whole step (the specification's
//! until it has). On the cable at the top step it reaches 100 % and is full.

/// Reads further apart than this mean the device was off in between.
const ACTIVE_GAP_MS: u64 = 5 * 60 * 1000;
/// Starting points: three hours from empty to full, twenty hours of play.
const CHARGE_TOTAL_MS: f64 = 3.0 * 3_600_000.0;
const DISCHARGE_TOTAL_MS: f64 = 20.0 * 3_600_000.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Entry {
    /// First read: where in the step is unknown, the middle is the best guess.
    Unknown,
    /// Arrived from the step below while charging: at the bottom.
    Up,
    /// Arrived from the step above: at the top.
    Down,
}

#[derive(Debug, Clone)]
pub struct Gauge {
    level: u8,
    max: u8,
    entry: Entry,
    estimate: f64,
    last_read_ms: Option<u64>,
    /// Time in use since the step began, in one direction only, to learn rates.
    step_ms: u64,
    step_charging: bool,
    charge_total_ms: f64,
    discharge_total_ms: f64,
    was_charging: bool,
}

/// What the gauge says now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Estimate {
    pub percent: u8,
    pub low: u8,
    pub high: u8,
    pub full: bool,
}

impl Default for Gauge {
    fn default() -> Self {
        Self {
            level: u8::MAX,
            max: 5,
            entry: Entry::Unknown,
            estimate: 0.0,
            last_read_ms: None,
            step_ms: 0,
            step_charging: false,
            charge_total_ms: CHARGE_TOTAL_MS,
            discharge_total_ms: DISCHARGE_TOTAL_MS,
            was_charging: false,
        }
    }
}

fn band(level: u8, max: u8) -> (f64, f64) {
    if level == 0 {
        return (0.0, 0.0);
    }
    let width = 100.0 / f64::from(max);
    let high = if level >= max { 100.0 } else { f64::from(level) * width };
    (f64::from(level - 1) * width, high)
}

impl Gauge {
    pub fn update(&mut self, level: u8, max: u8, charging: bool, now_ms: u64) -> Estimate {
        let max = max.max(1);
        let level = level.min(max);
        let gap = self.last_read_ms.map(|last| now_ms.saturating_sub(last));
        self.last_read_ms = Some(now_ms);
        let active = gap.filter(|gap| *gap <= ACTIVE_GAP_MS).unwrap_or(0);
        let (low, high) = band(level, max);

        if level != self.level || max != self.max {
            let first = self.level == u8::MAX || max != self.max;
            if !first {
                self.learn(level);
            }
            self.entry = if first {
                Entry::Unknown
            } else if level > self.level {
                Entry::Up
            } else {
                Entry::Down
            };
            self.estimate = match self.entry {
                Entry::Unknown => (low + high) / 2.0,
                Entry::Up => low,
                Entry::Down => high,
            };
            self.level = level;
            self.max = max;
            self.step_ms = 0;
            self.step_charging = charging;
        } else if active > 0 {
            let total = if charging { self.charge_total_ms } else { self.discharge_total_ms };
            let step = total / f64::from(max);
            let moved = active as f64 / step * (high - low);
            self.estimate += if charging { moved } else { -moved };
            if charging == self.step_charging {
                self.step_ms += active;
            } else {
                // Direction changed inside the step: no clean timing for it.
                self.step_charging = charging;
                self.entry = Entry::Unknown;
                self.step_ms = 0;
            }
        }

        // The charge flag going away at the top step, close to full: it
        // finished (an unplugged speaker further down keeps its estimate).
        if self.was_charging && !charging && level == max && self.estimate >= 95.0 {
            self.estimate = 100.0;
        }
        self.was_charging = charging;

        // Stay inside the step; below the top it cannot reach the next one,
        // that is the device's to say.
        let ceiling = if level == max {
            100.0
        } else if charging {
            high - 1.0
        } else {
            high
        };
        let floor = if level == 0 {
            0.0
        } else if charging {
            low
        } else {
            low + 1.0
        };
        self.estimate = self.estimate.clamp(floor.min(ceiling), ceiling);
        let full = charging && level == max && self.estimate >= 100.0;
        Estimate { percent: self.estimate.round() as u8, low: low as u8, high: high as u8, full }
    }

    /// A step crossed after one whole step in one direction times the rate.
    fn learn(&mut self, new_level: u8) {
        let crossed_up = new_level == self.level.saturating_add(1);
        let crossed_down = new_level.saturating_add(1) == self.level;
        let whole_step = match self.entry {
            Entry::Up => crossed_up && self.step_charging,
            Entry::Down => crossed_down && !self.step_charging,
            Entry::Unknown => false,
        };
        if !whole_step || self.step_ms == 0 {
            return;
        }
        let total = self.step_ms as f64 * f64::from(self.max);
        let blend = |old: f64, min: f64, max: f64| old * 0.5 + total.clamp(min, max) * 0.5;
        if crossed_up {
            self.charge_total_ms = blend(self.charge_total_ms, 0.5 * 3_600_000.0, 10.0 * 3_600_000.0);
        } else {
            self.discharge_total_ms = blend(self.discharge_total_ms, 2.0 * 3_600_000.0, 60.0 * 3_600_000.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: u64 = 60_000;

    #[test]
    fn a_first_read_sits_in_the_middle_of_its_step() {
        let mut gauge = Gauge::default();
        let e = gauge.update(5, 5, false, 0);
        assert_eq!((e.low, e.high, e.percent, e.full), (80, 100, 90, false));
    }

    #[test]
    fn playing_takes_the_estimate_down_and_a_step_down_starts_at_its_top() {
        let mut gauge = Gauge::default();
        gauge.update(5, 5, false, 0);
        // An hour of play at 20 h for five steps: a quarter of a 20-point step.
        for minute in 1..=60 {
            gauge.update(5, 5, false, minute * MIN);
        }
        assert_eq!(gauge.update(5, 5, false, 61 * MIN).percent, 85);
        // Switched off overnight: no change.
        assert_eq!(gauge.update(5, 5, false, 61 * MIN + 10 * 3_600_000).percent, 85);
        let down = gauge.update(4, 5, false, 62 * MIN + 10 * 3_600_000);
        assert_eq!((down.percent, down.low, down.high), (80, 60, 80));
    }

    #[test]
    fn charging_climbs_to_full_at_the_top_step() {
        let mut gauge = Gauge::default();
        gauge.update(4, 5, true, 0);
        let up = gauge.update(5, 5, true, MIN);
        assert_eq!(up.percent, 80, "a step reached charging starts at its bottom");
        let mut now = MIN;
        let mut last = up;
        // Three hours for five steps: 36 minutes for this one.
        for _ in 0..40 {
            now += MIN;
            last = gauge.update(5, 5, true, now);
        }
        assert_eq!(last.percent, 100);
        assert!(last.full);
    }

    #[test]
    fn below_the_top_the_estimate_waits_for_the_device() {
        let mut gauge = Gauge::default();
        gauge.update(3, 5, true, 0);
        let mut last = gauge.update(4, 5, true, MIN);
        for minute in 2..200 {
            last = gauge.update(4, 5, true, minute * MIN);
        }
        assert!(last.percent < 80 && !last.full, "{last:?}");
    }

    #[test]
    fn whole_steps_teach_the_rate() {
        let mut gauge = Gauge::default();
        gauge.update(5, 5, false, 0);
        gauge.update(4, 5, false, MIN); // entered 4 from above
        // Two hours for this step: 10 h for five, faster than the 20 h assumed.
        for minute in 2..=121 {
            gauge.update(4, 5, false, minute * MIN);
        }
        gauge.update(3, 5, false, 122 * MIN);
        assert!(gauge.discharge_total_ms < DISCHARGE_TOTAL_MS);
    }

    #[test]
    fn the_charge_flag_ending_near_full_means_full() {
        let mut gauge = Gauge::default();
        gauge.update(4, 5, true, 0);
        gauge.update(5, 5, true, MIN);
        let mut now = MIN;
        for _ in 0..34 {
            now += MIN;
            gauge.update(5, 5, true, now);
        }
        let done = gauge.update(5, 5, false, now + MIN);
        assert_eq!(done.percent, 100);
    }
}
