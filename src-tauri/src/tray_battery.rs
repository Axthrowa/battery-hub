//! Small, live battery icon for the Windows taskbar and notification area.
// Copyright (c) 2026 AxthrowA. All rights reserved.
//
// Layout (32x32): a dark rounded tile so the number reads on any taskbar,
// large digits across the top two thirds, and a level bar along the bottom.
// While charging, the bar shortens and a bolt sits at its right end.

use crate::devices::DeviceSnapshot;

pub fn any_charging(snapshot: &DeviceSnapshot) -> bool {
    snapshot
        .devices
        .iter()
        .any(|device| device.ok && device.charging && !device.full)
}

pub fn lowest_percent(snapshot: &DeviceSnapshot) -> Option<u8> {
    snapshot
        .online
        .iter()
        .filter(|device| !device.unverified)
        .filter_map(|device| device.percent)
        .min()
}

/// How the tray number should read. Full is only a completed gauge; the
/// yellow band is the approach to the low-battery line, not a mid charge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tone {
    Low,
    NearLow,
    Steady,
    Full,
}

fn tone(percent: u8) -> Tone {
    if percent >= 100 {
        Tone::Full
    } else if percent <= 20 {
        Tone::Low
    } else if percent <= 40 {
        Tone::NearLow
    } else {
        Tone::Steady
    }
}

fn ink(tone: Tone) -> [u8; 4] {
    match tone {
        Tone::Low => [255, 84, 96, 255],
        Tone::NearLow => [255, 196, 64, 255],
        Tone::Full => [64, 214, 132, 255],
        Tone::Steady => [255, 255, 255, 255],
    }
}

/// Level bar colour: white digits stay neutral, but the bar keeps a hue.
fn bar_ink(tone: Tone) -> [u8; 4] {
    match tone {
        Tone::Steady => [96, 196, 255, 255],
        other => ink(other),
    }
}

const TILE: [u8; 4] = [18, 23, 32, 255];
const OUTLINE: [u8; 4] = [0, 0, 0, 255];
const TRACK: [u8; 4] = [58, 68, 84, 255];
const BOLT: [u8; 4] = [255, 214, 51, 255];

fn digit_rows(digit: char) -> [u8; 7] {
    match digit {
        '0' => [0b111, 0b101, 0b101, 0b101, 0b101, 0b101, 0b111],
        '1' => [0b010, 0b110, 0b010, 0b010, 0b010, 0b010, 0b111],
        '2' => [0b111, 0b001, 0b001, 0b111, 0b100, 0b100, 0b111],
        '3' => [0b111, 0b001, 0b001, 0b111, 0b001, 0b001, 0b111],
        '4' => [0b101, 0b101, 0b101, 0b111, 0b001, 0b001, 0b001],
        '5' => [0b111, 0b100, 0b100, 0b111, 0b001, 0b001, 0b111],
        '6' => [0b111, 0b100, 0b100, 0b111, 0b101, 0b101, 0b111],
        '7' => [0b111, 0b001, 0b001, 0b010, 0b010, 0b010, 0b010],
        '8' => [0b111, 0b101, 0b101, 0b111, 0b101, 0b101, 0b111],
        '9' => [0b111, 0b101, 0b101, 0b111, 0b001, 0b001, 0b111],
        _ => [0; 7],
    }
}

const BOLT_ROWS: [u8; 8] = [
    0b0000_1110,
    0b0001_1100,
    0b0011_1000,
    0b0111_1110,
    0b0001_1100,
    0b0011_1000,
    0b0011_0000,
    0b0010_0000,
];

fn pixel(rgba: &mut [u8], x: isize, y: isize, color: [u8; 4]) {
    if (0..32).contains(&x) && (0..32).contains(&y) {
        let index = (y as usize * 32 + x as usize) * 4;
        rgba[index..index + 4].copy_from_slice(&color);
    }
}

fn rect(rgba: &mut [u8], x: isize, y: isize, width: isize, height: isize, color: [u8; 4]) {
    for row in y..y + height {
        for column in x..x + width {
            pixel(rgba, column, row, color);
        }
    }
}

/// Dark rounded square behind everything, so light and dark taskbars both
/// give the digits full contrast.
fn tile(rgba: &mut [u8]) {
    rect(rgba, 0, 0, 32, 32, TILE);
    for (x, y) in [(0, 0), (1, 0), (0, 1), (31, 0), (30, 0), (31, 1)] {
        pixel(rgba, x, y, [0; 4]);
        pixel(rgba, x, 31 - y, [0; 4]);
    }
}

/// Paints a bitmap glyph; `outline` first grows it by one pixel in black.
fn blit(
    rgba: &mut [u8],
    rows: &[u8],
    width: isize,
    origin: (isize, isize),
    scale: (isize, isize),
    color: [u8; 4],
    outline: bool,
) {
    for (row, bits) in rows.iter().enumerate() {
        for column in 0..width {
            if bits & (1 << (width - 1 - column)) == 0 {
                continue;
            }
            let x = origin.0 + column * scale.0;
            let y = origin.1 + row as isize * scale.1;
            if outline {
                rect(rgba, x - 1, y - 1, scale.0 + 2, scale.1 + 2, OUTLINE);
            } else {
                rect(rgba, x, y, scale.0, scale.1, color);
            }
        }
    }
}

fn paint_digits(rgba: &mut [u8], percent: u8, color: [u8; 4]) {
    let digits = percent.to_string();
    // Two digits get extra-wide strokes; "100" narrows to fit the tile.
    let (scale_x, gap) = if digits.len() >= 3 { (3, 1) } else { (4, 2) };
    let scale_y = 3;
    let glyph = 3 * scale_x;
    let text_width = digits.len() as isize * glyph + (digits.len() as isize - 1) * gap;
    let start_x = (32 - text_width) / 2;
    let start_y = 1;

    for outline in [true, false] {
        for (index, digit) in digits.chars().enumerate() {
            let origin_x = start_x + index as isize * (glyph + gap);
            blit(
                rgba,
                &digit_rows(digit),
                3,
                (origin_x, start_y),
                (scale_x, scale_y),
                color,
                outline,
            );
        }
    }
}

fn paint_bar(rgba: &mut [u8], percent: u8, charging: bool, color: [u8; 4]) {
    let (x, y, height) = (2, 25, 5);
    let width = if charging { 20 } else { 28 };
    rect(rgba, x, y, width, height, TRACK);
    let fill = (width * percent as isize / 100).max(if percent > 0 { 2 } else { 0 });
    rect(rgba, x, y, fill, height, color);
}

pub fn charging_icon_rgba() -> Vec<u8> {
    let mut rgba = vec![0; 32 * 32 * 4];
    tile(&mut rgba);
    blit(&mut rgba, &BOLT_ROWS, 8, (4, 4), (3, 3), BOLT, false);
    rgba
}

pub fn charging_icon() -> tauri::image::Image<'static> {
    tauri::image::Image::new_owned(charging_icon_rgba(), 32, 32)
}

pub fn icon_rgba(percent: u8, charging: bool) -> Vec<u8> {
    let percent = percent.min(100);
    let tone = tone(percent);
    let mut rgba = vec![0; 32 * 32 * 4];
    tile(&mut rgba);
    paint_digits(&mut rgba, percent, ink(tone));
    paint_bar(&mut rgba, percent, charging, bar_ink(tone));
    if charging {
        blit(&mut rgba, &BOLT_ROWS, 8, (23, 24), (1, 1), BOLT, false);
    }
    rgba
}

pub fn icon(percent: u8, charging: bool) -> tauri::image::Image<'static> {
    tauri::image::Image::new_owned(icon_rgba(percent, charging), 32, 32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(rgba: &[u8], color: [u8; 4]) -> usize {
        rgba.chunks(4).filter(|pixel| *pixel == color).count()
    }

    #[test]
    fn low_near_and_full_use_distinct_number_colors() {
        let low = icon_rgba(12, false);
        let near = icon_rgba(32, false);
        let steady = icon_rgba(70, false);
        let full = icon_rgba(100, false);
        assert!(count(&low, ink(Tone::Low)) > 40);
        assert!(count(&near, ink(Tone::NearLow)) > 40);
        assert!(count(&steady, ink(Tone::Steady)) > 40);
        assert!(count(&full, ink(Tone::Full)) > 20);
        assert_eq!(count(&low, ink(Tone::Full)), 0);
        assert_eq!(count(&full, ink(Tone::Low)), 0);
        assert_eq!(count(&near, ink(Tone::Low)), 0);
    }

    #[test]
    fn charging_icon_uses_the_bolt_color() {
        let icon = charging_icon_rgba();
        assert!(count(&icon, BOLT) > 30);
    }

    #[test]
    fn charging_keeps_the_percent_and_adds_a_bolt() {
        let plain = icon_rgba(55, false);
        let charging = icon_rgba(55, true);
        assert_eq!(count(&plain, BOLT), 0);
        assert!(count(&charging, BOLT) > 10);
        assert!(count(&charging, ink(Tone::Steady)) > 40);
    }
}
