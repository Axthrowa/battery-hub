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
/**
 * How long a full battery lasts in use for each kind of device, by the
 * usual specifications: a guide until the device's own rate is known.
 */
const TYPICAL_HOURS: Record<string, number> = {
  mouse: 70,
  keyboard: 120,
  headset: 30,
  speaker: 20,
  gamepad: 20,
  device: 40,
};

/** Percent used per millisecond of use, when there is enough and it is believable. */
function drainRate(consumed: number | null | undefined, active: number | null | undefined, minPoints: number, minMs: number) {
  if (consumed == null || active == null || consumed < minPoints || active < minMs) return null;
  const rate = consumed / active;
  return rate * HOUR > MAX_POINTS_PER_HOUR ? null : rate;
}

export interface RemainingEstimate {
  ms: number;
  /** From the typical life of this kind of device, not this one's own use. */
  typical: boolean;
}

/**
 * How long the current level should last in use. The device's own rate,
 * learned from the time it was actually on: this charge's once it has used
 * five points, else everything it has used lately (three points and twenty
 * minutes are enough), else the last full cycle. Until then, the typical life
 * of its kind, marked as such.
 */
export function remainingEstimate(sample: ChargeSample): RemainingEstimate | null {
  const left = sample.percent;
  if (left == null || left <= 0) return null;
  const rate =
    drainRate(sample.consumedPercent, sample.batteryActiveMs, 5, 30 * 60_000) ??
    drainRate(sample.drainPoints, sample.drainMs, 3, 20 * 60_000) ??
    drainRate(sample.previousConsumedPercent, sample.previousBatteryActiveMs, 5, 30 * 60_000);
  if (rate != null && rate > 0) return { ms: left / rate, typical: false };
  const hours = TYPICAL_HOURS[sample.kind ?? "device"] ?? TYPICAL_HOURS.device;
  return { ms: (left / 100) * hours * HOUR, typical: true };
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
