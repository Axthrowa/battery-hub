// Copyright (c) 2026 AxthrowA. All rights reserved.
const COLOURS = { good: "#00e676", fair: "#ffb300", poor: "#ff1744" };

export function levelTone(percent: number): keyof typeof COLOURS {
  return percent >= 50 ? "good" : percent >= 20 ? "fair" : "poor";
}

export function levelColor(percent: number | null, online: boolean) {
  return online && percent !== null ? COLOURS[levelTone(percent)] : "#4b5563";
}
