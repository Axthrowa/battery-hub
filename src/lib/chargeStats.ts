// Copyright (c) 2026 AxthrowA. All rights reserved.
export interface ChargeSample {
  percent: number | null;
  consumedPercent?: number | null;
  batteryRuntimeMs?: number | null;
  previousConsumedPercent?: number | null;
  previousBatteryRuntimeMs?: number | null;
  /** Time actually in use since the full charge, and in the last cycle. */
  batteryActiveMs?: number | null;
  previousBatteryActiveMs?: number | null;
  /** Points used per time in use over the device's recent life. */
  drainPoints?: number | null;
  drainMs?: number | null;
  kind?: string;
}

const HOUR = 3_600_000;
/** Faster than this is a misread (a level jumping on reconnect), not use. */
const MAX_POINTS_PER_HOUR = 60;

/** Percent used per millisecond of use, when there is enough and it is believable. */
function drainRate(consumed: number | null | undefined, active: number | null | undefined, minPoints: number, minMs: number) {
  if (consumed == null || active == null || consumed < minPoints || active < minMs) return null;
  const rate = consumed / active;
  return rate * HOUR > MAX_POINTS_PER_HOUR ? null : rate;
}

/**
 * How long the current level should last in use, in milliseconds: always an
 * estimate, and only from this device's own measured use — this charge's once
 * it has used five points, else everything it has used lately (three points
 * and twenty minutes are enough), else the last full cycle. With less than
 * that there is no estimate at all, rather than a guess dressed as one.
 */
export function remainingEstimate(sample: ChargeSample): number | null {
  const left = sample.percent;
  if (left == null || left <= 0) return null;
  const rate =
    drainRate(sample.consumedPercent, sample.batteryActiveMs, 5, 30 * 60_000) ??
    drainRate(sample.drainPoints, sample.drainMs, 3, 20 * 60_000) ??
    drainRate(sample.previousConsumedPercent, sample.previousBatteryActiveMs, 5, 30 * 60_000);
  return rate != null && rate > 0 ? left / rate : null;
}

/** "2 gün 4 saat": two units at most, the largest first. */
export function formatDuration(ms: number, units: { day: string; hour: string; minute: string }): string {
  const totalMinutes = Math.max(0, Math.round(ms / 60_000));
  const days = Math.floor(totalMinutes / 1_440);
  const hours = Math.floor((totalMinutes % 1_440) / 60);
  const minutes = totalMinutes % 60;
  if (days > 0) return hours > 0 ? `${days} ${units.day} ${hours} ${units.hour}` : `${days} ${units.day}`;
  if (hours > 0) return minutes > 0 ? `${hours} ${units.hour} ${minutes} ${units.minute}` : `${hours} ${units.hour}`;
  return `${minutes} ${units.minute}`;
}

export function formatRuntime(ms: number, day: string, hour: string, minute: string): string {
  const totalMinutes = Math.max(0, Math.round(ms / 60_000));
  const days = Math.floor(totalMinutes / 1_440);
  const hours = Math.floor((totalMinutes % 1_440) / 60);
  const minutes = totalMinutes % 60;
  if (days > 0) return hours > 0 ? `${days}${day} ${hours}${hour}` : `${days}${day}`;
  if (hours > 0) return minutes > 0 ? `${hours}${hour} ${minutes}${minute}` : `${hours}${hour}`;
  return `${minutes}${minute}`;
}
