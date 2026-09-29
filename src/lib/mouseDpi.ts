// Copyright (c) 2026 AxthrowA. All rights reserved.

/** Accepted DPI values as [from, to, step] runs, as the backend reports them. */
export type DpiRanges = [number, number, number][];

/** Slider limits: the whole span, stepped by the finest step on offer. */
export function dpiBounds(ranges: DpiRanges): { min: number; max: number; step: number } | null {
  if (ranges.length === 0) return null;
  return {
    min: Math.min(...ranges.map(([from]) => from)),
    max: Math.max(...ranges.map(([, to]) => to)),
    step: Math.max(1, Math.min(...ranges.map(([, , step]) => step))),
  };
}

/** The accepted value nearest to `value`, so only what the mouse takes is sent. */
export function snapDpi(ranges: DpiRanges, value: number): number {
  let best = value;
  let bestGap = Infinity;
  for (const [from, to, step] of ranges) {
    const clamped = Math.min(Math.max(value, from), to);
    const snapped = Math.min(to, from + Math.round((clamped - from) / step) * step);
    const gap = Math.abs(snapped - value);
    if (gap < bestGap) {
      best = snapped;
      bestGap = gap;
    }
  }
  return best;
}
