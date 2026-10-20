// Copyright (c) 2026 AxthrowA. All rights reserved.
import type { HistorySample } from "./history";

/** Where a charge is: the fast part, or the slow top-up a lithium cell does
 *  near full (constant-voltage, often called trickle). */
export type ChargePhase = "fast" | "trickle";

export interface ChargeProgress {
  phase: ChargePhase;
  /** Points per hour over the last stretch of this charge. */
  perHour: number;
  /** Minutes to full at that pace, an estimate. */
  minutesToFull: number | null;
}

/** Enough of this charge to tell a pace. */
const MIN_POINTS = 3;
const MIN_SPAN_S = 10 * 60;
/** The pace now is judged over this much of the end of the charge. */
const RECENT_S = 30 * 60;
/** A break in readings longer than this ends the run being looked at. */
const GAP_S = 20 * 60;

/** The current charge's pace and phase from the history samples
 *  (`[seconds, percent, charging]`), or null while there is too little. */
export function chargeProgress(samples: HistorySample[], level: number | null): ChargeProgress | null {
  if (level == null || level >= 100) return null;
  // The unbroken charging run at the end of the record.
  const run: HistorySample[] = [];
  for (let i = samples.length - 1; i >= 0; i--) {
    const sample = samples[i];
    if (!sample[2]) break;
    if (run.length && run[0][0] - sample[0] > GAP_S) break;
    run.unshift(sample);
  }
  if (run.length < MIN_POINTS || run[run.length - 1][0] - run[0][0] < MIN_SPAN_S) return null;
  const end = run[run.length - 1];
  const recentStart = run.find((s) => end[0] - s[0] <= RECENT_S) ?? run[0];
  const span = (s: HistorySample, e: HistorySample) => (e[0] - s[0]) / 3600;
  const rate = (s: HistorySample, e: HistorySample) => (span(s, e) > 0 ? (e[1] - s[1]) / span(s, e) : 0);
  const recent = rate(recentStart, end);
  const overall = rate(run[0], end);
  if (recent <= 0) return null;
  // Slowing to under half of the charge's pace past 80% is the top-up.
  const phase: ChargePhase = level >= 80 && recent < overall * 0.5 ? "trickle" : "fast";
  return { phase, perHour: recent, minutesToFull: Math.round(((100 - level) / recent) * 60) };
}
