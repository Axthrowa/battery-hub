//! Small, live battery icon for the Windows taskbar and notification area.
// Copyright (c) 2026 AxthrowA. All rights reserved.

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
        Tone::Low => [235, 74, 88, 255],
        Tone::NearLow => [242, 186, 64, 255],
        Tone::Full => [48, 198, 122, 255],
        Tone::Steady => [236, 242, 248, 255],
    }
}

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

fn paint_digits(rgba: &mut [u8], percent: u8, color: [u8; 4]) {
    let digits = percent.to_string();
    let scale: isize = if digits.len() >= 3 { 2 } else { 3 };
    let glyph = 3 * scale;
    let gap = if scale >= 3 { 2 } else { 1 };
    let text_width = digits.len() as isize * glyph + (digits.len() as isize - 1) * gap;
    let text_height = 7 * scale;
    let start_x = (32 - text_width) / 2;
    let start_y = (30 - text_height) / 2;
    let shadow = [6, 10, 16, 255];

    for (index, digit) in digits.chars().enumerate() {
        let origin_x = start_x + index as isize * (glyph + gap);
        for (row, bits) in digit_rows(digit).iter().enumerate() {
            for column in 0..3 {
                if bits & (0b100 >> column) == 0 {
                    continue;
                }
                rect(
                    rgba,
                    origin_x + column * scale + 1,
                    start_y + row as isize * scale + 1,
                    scale,
                    scale,
                    shadow,
                );
            }
        }
    }

    for (index, digit) in digits.chars().enumerate() {
        let origin_x = start_x + index as isize * (glyph + gap);
        for (row, bits) in digit_rows(digit).iter().enumerate() {
            for column in 0..3 {
                if bits & (0b100 >> column) == 0 {
                    continue;
                }
                rect(
                    rgba,
                    origin_x + column * scale,
                    start_y + row as isize * scale,
                    scale,
                    scale,
                    color,
                );
            }
        }
    }
}

fn paint_bolt(rgba: &mut [u8], color: [u8; 4]) {
    let rows: [u8; 10] = [
        0b00011100,
        0b00111100,
        0b01111110,
        0b11111100,
        0b00111100,
        0b01111000,
        0b11110000,
        0b01100000,
        0b01000000,
        0b00000000,
    ];
    let scale = 2;
    let start_x = 8;
    let start_y = 7;
    for (row, bits) in rows.iter().enumerate() {
        for column in 0..8 {
            if bits & (0b1000_0000 >> column) == 0 {
                continue;
            }
            rect(
                rgba,
                start_x + column * scale,
                start_y + row as isize * scale,
                scale,
                scale,
                color,
            );
        }
    }
}

fn battery_frame(rgba: &mut [u8], color: [u8; 4]) {
    let edge = [214, 226, 236, 255];
    let well = [16, 24, 34, 255];
    rect(rgba, 1, 4, 26, 24, edge);
    rect(rgba, 3, 6, 22, 20, well);
    rect(rgba, 27, 12, 4, 8, edge);
    rect(rgba, 28, 14, 2, 4, color);
}

pub fn charging_icon_rgba() -> Vec<u8> {
    let color = [242, 206, 64, 255];
    let mut rgba = vec![0; 32 * 32 * 4];
    battery_frame(&mut rgba, color);
    paint_bolt(&mut rgba, color);
    rgba
}

pub fn charging_icon() -> tauri::image::Image<'static> {
    tauri::image::Image::new_owned(charging_icon_rgba(), 32, 32)
}

pub fn icon_rgba(percent: u8) -> Vec<u8> {
    let percent = percent.min(100);
    let tone = tone(percent);
    let color = ink(tone);
    let mut rgba = vec![0; 32 * 32 * 4];
    battery_frame(&mut rgba, color);
    let meter = (18 * percent as isize / 100).max(if percent > 0 { 2 } else { 0 });
    rect(&mut rgba, 5, 22, meter, 3, color);
    paint_digits(&mut rgba, percent, color);
    rgba
}

pub fn icon(percent: u8) -> tauri::image::Image<'static> {
    tauri::image::Image::new_owned(icon_rgba(percent), 32, 32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(rgba: &[u8], color: [u8; 4]) -> usize {
        rgba.chunks(4).filter(|pixel| *pixel == color).count()
    }

    #[test]
    fn low_near_and_full_use_distinct_number_colors() {
        let low = icon_rgba(12);
        let near = icon_rgba(32);
        let steady = icon_rgba(70);
        let full = icon_rgba(100);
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
        assert!(count(&icon, [242, 206, 64, 255]) > 30);
    }
}
