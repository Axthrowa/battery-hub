// Copyright (c) 2026 AxthrowA. All rights reserved.
import type { MouseChange, MouseConfig } from "./bridge";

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

/** What to send for the chosen values: only what differs from the mouse, so the rest stays untouched. */
export function sensorChange(
  config: Pick<MouseConfig, "dpi" | "stage" | "stages" | "pollingHz">,
  chosen: { stage: number | null; dpi: number | null; rate: number | null },
): MouseChange {
  const { stage, dpi, rate } = chosen;
  const hasStages = config.stages.length > 0 && stage !== null;
  const change: MouseChange = {};
  if (rate !== null && rate !== config.pollingHz) change.pollingHz = rate;
  if (hasStages && stage !== config.stage) change.stage = stage;
  const baseline = hasStages ? config.stages[stage] || null : config.dpi;
  if (dpi !== null && dpi !== baseline) {
    change.dpi = dpi;
    // The mouse's own button may have moved the stage since it was read; a
    // DPI without its stage would then overwrite another one.
    if (hasStages) change.stage = stage;
  }
  return change;
}
