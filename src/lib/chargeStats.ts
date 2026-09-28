// Copyright (c) 2026 AxthrowA. All rights reserved.
export interface ChargeSample {
  percent: number | null;
  consumedPercent?: number | null;
  batteryRuntimeMs?: number | null;
  previousConsumedPercent?: number | null;
  previousBatteryRuntimeMs?: number | null;
}

/** Percent consumed per millisecond, when both numbers are real. */
function drainRate(consumed: number | null | undefined, elapsed: number | null | undefined) {
  if (consumed == null || elapsed == null || consumed <= 0 || elapsed <= 0) return null;
  return consumed / elapsed;
}

/**
 * How long the current level should last.
 *
 * The open cycle is used once it has dropped by at least five points.
 * Otherwise the previous completed cycle is used. Neither one means there
 * is no estimate yet.
 */
export function remainingRuntimeMs(sample: ChargeSample): number | null {
  const left = sample.percent;
  if (left == null || left <= 0) return null;
  const current = (sample.consumedPercent ?? 0) >= 5
    ? drainRate(sample.consumedPercent, sample.batteryRuntimeMs)
    : null;
  const previous = drainRate(sample.previousConsumedPercent, sample.previousBatteryRuntimeMs);
  const rate = current ?? previous;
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
