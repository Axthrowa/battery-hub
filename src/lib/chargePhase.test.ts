// Copyright (c) 2026 AxthrowA. All rights reserved.
import { describe, expect, it } from "vitest";
import { chargeProgress } from "./chargePhase";
import type { HistorySample } from "./history";

const minute = 60;

describe("charge progress", () => {
  it("needs a charging run of some length", () => {
    expect(chargeProgress([], 50)).toBeNull();
    expect(chargeProgress([[0, 40, 1], [60, 41, 1]], 41)).toBeNull();
    expect(chargeProgress([[0, 40, 0], [600, 40, 0], [1200, 40, 0]], 40)).toBeNull();
  });

  it("tells the pace and the time to full while charging fast", () => {
    // One point a minute: 60 per hour, 40 points left → 40 minutes.
    const samples: HistorySample[] = Array.from({ length: 21 }, (_, i) => [i * minute, 40 + i, 1]);
    const found = chargeProgress(samples, 60)!;
    expect(found.phase).toBe("fast");
    expect(Math.round(found.perHour)).toBe(60);
    expect(found.minutesToFull).toBe(40);
  });

  it("calls a slow top-up past 80% trickle", () => {
    const fast: HistorySample[] = Array.from({ length: 41 }, (_, i) => [i * minute, 45 + i, 1]); // to 85 in 40 min
    const slow: HistorySample[] = Array.from({ length: 6 }, (_, i) => [(41 + i * 6) * minute, 85 + Math.floor(i / 2), 1]);
    const found = chargeProgress([...fast, ...slow], 87)!;
    expect(found.phase).toBe("trickle");
  });

  it("ignores an earlier charge before a break", () => {
    const old: HistorySample[] = [[0, 10, 1], [600, 20, 1], [1200, 30, 1]];
    const unplugged: HistorySample[] = [[1800, 30, 0]];
    const now: HistorySample[] = [[3600, 50, 1], [3900, 51, 1]];
    expect(chargeProgress([...old, ...unplugged, ...now], 51)).toBeNull();
  });
});
