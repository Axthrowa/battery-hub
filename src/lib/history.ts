// Copyright (c) 2026 AxthrowA. All rights reserved.

/** One stored reading, as the tray keeps it: [seconds, percent, 1 if charging]. */
export type HistorySample = [number, number, number];

/**
 * The tray writes a reading at least every 15 minutes while a device answers,
 * so a longer silence is a gap in the record — asleep, switched off, or the
 * app not running — and the line breaks there rather than inventing a slope.
 */
const GAP_MS = 45 * 60_000;
/** The same for readings thinned to one an hour (see `hourly`). */
export const HOURLY_GAP_MS = 2 * 60 * 60_000;

export interface TrendRun {
  /** SVG path data. */
  d: string;
  charging: boolean;
  /** First and last x of the run, to close an area under it. */
  x0: number;
  x1: number;
}

/**
 * The readings between `fromMs` and `toMs` as drawable runs in a
 * `width` × `height` box (0% at the bottom). A run ends at a gap and where
 * the cable goes in or out; a charging run starts from the last point before
 * it, so the line stays joined where nothing is missing.
 */
export function trendRuns(
  samples: HistorySample[],
  fromMs: number,
  toMs: number,
  width: number,
  height: number,
  gapMs: number = GAP_MS,
): TrendRun[] {
  const span = Math.max(1, toMs - fromMs);
  const x = (ms: number) => ((ms - fromMs) / span) * width;
  const y = (percent: number) => height - (Math.min(100, Math.max(0, percent)) / 100) * height;
  const runs: { points: [number, number][]; charging: boolean }[] = [];
  let previous: HistorySample | null = null;
  for (const sample of samples) {
    const ms = sample[0] * 1000;
    if (ms < fromMs || ms > toMs) continue;
    const charging = sample[2] !== 0;
    const point: [number, number] = [x(ms), y(sample[1])];
    const current = runs[runs.length - 1];
    const gap = !previous || ms - previous[0] * 1000 > gapMs;
    if (!current || gap) {
      runs.push({ points: [point], charging });
    } else if (current.charging !== charging) {
      const last = current.points[current.points.length - 1];
      runs.push({ points: [last, point], charging });
    } else {
      current.points.push(point);
    }
    previous = sample;
  }
  return runs.map((run) => ({
    charging: run.charging,
    x0: run.points[0][0],
    x1: run.points[run.points.length - 1][0],
    d:
      run.points.length === 1
        ? `M${run.points[0][0].toFixed(1)} ${run.points[0][1].toFixed(1)}h0.01`
        : run.points.map(([px, py], i) => `${i ? "L" : "M"}${px.toFixed(1)} ${py.toFixed(1)}`).join(""),
  }));
}

/**
 * At most one reading per hour (the last of each), for a sparkline a few
 * dozen pixels wide. A change of cable inside the hour is kept, so a short
 * charge still shows.
 */
export function hourly(samples: HistorySample[]): HistorySample[] {
  const out: HistorySample[] = [];
  for (const sample of samples) {
    const last = out[out.length - 1];
    if (last && Math.floor(last[0] / 3600) === Math.floor(sample[0] / 3600) && last[2] === sample[2]) {
      out[out.length - 1] = sample;
    } else {
      out.push(sample);
    }
  }
  return out;
}

/** Lowest and highest level in the window, for the chart's spoken summary. */
export function levelRange(samples: HistorySample[], fromMs: number): [number, number] | null {
  const levels = samples.filter((s) => s[0] * 1000 >= fromMs).map((s) => s[1]);
  return levels.length ? [Math.min(...levels), Math.max(...levels)] : null;
}
