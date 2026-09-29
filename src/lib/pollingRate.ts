// Copyright (c) 2026 AxthrowA. All rights reserved.

/** The rates devices are actually set to. */
export const STANDARD_RATES = [125, 250, 500, 1000, 2000, 4000, 8000] as const;

/** The standard rate a measurement sits closest to, on a log scale. */
export function nearestStandard(hz: number): number {
  let best: number = STANDARD_RATES[0];
  for (const rate of STANDARD_RATES) {
    if (Math.abs(Math.log2(rate / hz)) < Math.abs(Math.log2(best / hz))) best = rate;
  }
  return best;
}

export function median(values: number[]): number | null {
  if (values.length === 0) return null;
  const sorted = [...values].sort((a, b) => a - b);
  const mid = Math.floor(sorted.length / 2);
  return sorted.length % 2 ? sorted[mid] : (sorted[mid - 1] + sorted[mid]) / 2;
}

/**
 * Mouse rate from report timestamps (ms): the median gap between reports,
 * which ignores the pauses when the mouse slows down. Gaps longer than 20 ms
 * are the mouse standing still, not its polling interval.
 */
export function mouseRate(stamps: number[]): number | null {
  const gaps: number[] = [];
  for (let i = 1; i < stamps.length; i++) {
    const gap = stamps[i] - stamps[i - 1];
    if (gap > 0 && gap < 20) gaps.push(gap);
  }
  if (gaps.length < 20) return null;
  const typical = median(gaps);
  return typical ? 1000 / typical : null;
}

/**
 * Keyboard estimate: a keyboard only reports when a key changes, so its
 * interval shows up as the shortest gap between two different keys going
 * down. Several near-simultaneous presses are needed for that gap to be the
 * report interval rather than the typist.
 */
export function keyboardRate(gaps: number[]): number | null {
  const usable = gaps.filter((gap) => gap > 0.05 && gap < 20).sort((a, b) => a - b);
  if (usable.length < 5) return null;
  // The low end of the gaps, not the single smallest, so one odd pair of
  // timestamps does not decide it.
  const low = usable.slice(0, Math.max(3, Math.floor(usable.length / 10)));
  const typical = median(low);
  return typical ? 1000 / typical : null;
}
