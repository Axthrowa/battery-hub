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
}

const HOUR = 3_600_000;
/** Below this there is too little to go on: a point or two is rounding. */
const MIN_POINTS = 5;
const MIN_ACTIVE = 30 * 60_000;
/** Faster than this is a misread (a level jumping on reconnect), not use. */
const MAX_POINTS_PER_HOUR = 60;

/** Percent used per millisecond of use, when the numbers are enough and believable. */
function drainRate(consumed: number | null | undefined, active: number | null | undefined) {
  if (consumed == null || active == null || consumed < MIN_POINTS || active < MIN_ACTIVE) return null;
  const rate = consumed / active;
  return rate * HOUR > MAX_POINTS_PER_HOUR ? null : rate;
}

/**
 * How long the current level should last in use.
 *
 * The rate is points used per hour the device was actually on (not the
 * days it sat asleep or switched off), from the open cycle once it has
 * enough to go on, else from the previous one. Neither: no estimate yet.
 */
export function remainingRuntimeMs(sample: ChargeSample): number | null {
  const left = sample.percent;
  if (left == null || left <= 0) return null;
  const rate =
    drainRate(sample.consumedPercent, sample.batteryActiveMs) ??
    drainRate(sample.previousConsumedPercent, sample.previousBatteryActiveMs);
  if (rate == null || rate <= 0) return null;
  return left / rate;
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
