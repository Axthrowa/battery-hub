// Copyright (c) 2026 AxthrowA. All rights reserved.
import { describe, expect, it } from "vitest";
import { dailyRanges } from "./BatteryTrend";

describe("dailyRanges", () => {
  it("gives each day its lowest, highest and mean level, and null for an empty day", () => {
    const from = Date.UTC(2026, 0, 1);
    const at = (day: number, hour: number) => (from + day * 86_400_000 + hour * 3_600_000) / 1000;
    const samples: [number, number, number][] = [[at(0, 1), 90, 0], [at(0, 5), 70, 0], [at(2, 3), 40, 1], [at(5, 0), 10, 0]];
    expect(dailyRanges(samples, from, 3)).toEqual([{ min: 70, max: 90, mean: 80 }, null, { min: 40, max: 40, mean: 40 }]);
  });
});
