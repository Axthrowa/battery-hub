// Copyright (c) 2026 AxthrowA. All rights reserved.
import { describe, expect, it } from "vitest";
import { HOURLY_GAP_MS, hourly, levelRange, trendRuns, type HistorySample } from "./history";

const MIN = 60;

describe("trendRuns", () => {
  it("maps time across and level up, 100% at the top", () => {
    const runs = trendRuns([[0, 100, 0], [10 * MIN, 0, 0]], 0, 10 * MIN * 1000, 100, 50);
    expect(runs).toEqual([{ charging: false, d: "M0.0 0.0L100.0 50.0", x0: 0, x1: 100 }]);
  });

  it("breaks the line at a gap instead of drawing a slope across it", () => {
    const samples: HistorySample[] = [[0, 90, 0], [15 * MIN, 89, 0], [3 * 60 * MIN, 70, 0], [3 * 60 * MIN + 15 * MIN, 69, 0]];
    const runs = trendRuns(samples, 0, 4 * 3600 * 1000, 100, 100);
    expect(runs).toHaveLength(2);
  });

  it("starts a charging run from the last point before it", () => {
    const samples: HistorySample[] = [[0, 50, 0], [15 * MIN, 48, 0], [30 * MIN, 60, 1], [45 * MIN, 70, 1]];
    const runs = trendRuns(samples, 0, 45 * MIN * 1000, 45, 100);
    expect(runs.map((r) => r.charging)).toEqual([false, true]);
    expect(runs[1].d.startsWith("M15.0 52.0")).toBe(true);
  });

  it("leaves out readings outside the window and draws a lone point as a dot", () => {
    const runs = trendRuns([[0, 50, 0], [7200, 40, 0]], 3_600_000, 10_800_000, 100, 100);
    expect(runs).toEqual([{ charging: false, d: "M50.0 60.0h0.01", x0: 50, x1: 50 }]);
  });
});

describe("hourly", () => {
  it("keeps the last reading of each hour, and every change of cable", () => {
    const samples: HistorySample[] = [[0, 90, 0], [900, 89, 0], [1800, 88, 1], [2700, 92, 1], [3600, 95, 1]];
    expect(hourly(samples)).toEqual([[900, 89, 0], [2700, 92, 1], [3600, 95, 1]]);
  });
});

describe("a sparkline of hourly readings", () => {
  it("stays one line through a day of quarter-hour readings", () => {
    const day: HistorySample[] = Array.from({ length: 96 }, (_, i) => [i * 900, 90 - Math.floor(i / 8), 0]);
    const runs = trendRuns(hourly(day), 0, 86_400_000, 120, 24, HOURLY_GAP_MS);
    expect(runs).toHaveLength(1);
  });
});

describe("levelRange", () => {
  it("is the lowest and highest level since a time", () => {
    expect(levelRange([[0, 10, 0], [100, 80, 0], [200, 40, 0]], 100_000)).toEqual([40, 80]);
    expect(levelRange([], 0)).toBeNull();
  });
});
