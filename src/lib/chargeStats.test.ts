// Copyright (c) 2026 AxthrowA. All rights reserved.
import { describe, expect, it } from "vitest";
import { formatDuration, formatRuntime, remainingEstimate } from "./chargeStats";

const HOUR = 3_600_000;

describe("remainingEstimate", () => {
  it("comes from the device's own measured use", () => {
    // 20 points in 10 hours of use: 2 an hour, so 60% lasts 30 hours.
    expect(remainingEstimate({ percent: 60, consumedPercent: 20, batteryActiveMs: 10 * HOUR })).toBe(30 * HOUR);
  });

  it("falls back to recent drain, then the last cycle", () => {
    expect(remainingEstimate({ percent: 50, drainPoints: 5, drainMs: 5 * HOUR })).toBe(50 * HOUR);
    expect(
      remainingEstimate({ percent: 50, previousConsumedPercent: 50, previousBatteryActiveMs: 25 * HOUR }),
    ).toBe(25 * HOUR);
  });

  it("offers nothing rather than a guess when too little was measured", () => {
    expect(remainingEstimate({ percent: 80, kind: "mouse" })).toBeNull();
    expect(remainingEstimate({ percent: 80, consumedPercent: 2, batteryActiveMs: 10 * HOUR })).toBeNull();
    expect(remainingEstimate({ percent: null, consumedPercent: 20, batteryActiveMs: 10 * HOUR })).toBeNull();
  });

  it("ignores a rate no real use produces", () => {
    expect(remainingEstimate({ percent: 50, consumedPercent: 90, batteryActiveMs: HOUR })).toBeNull();
  });
});

describe("formatDuration", () => {
  const units = { day: "gün", hour: "saat", minute: "dk" };
  it("names two units at most, largest first", () => {
    expect(formatDuration((2 * 24 + 4) * HOUR + 20 * 60_000, units)).toBe("2 gün 4 saat");
    expect(formatDuration(3 * HOUR, units)).toBe("3 saat");
    expect(formatDuration(90 * 60_000, units)).toBe("1 saat 30 dk");
    expect(formatDuration(5 * 60_000, units)).toBe("5 dk");
    expect(formatRuntime((2 * 24 + 4) * HOUR, "g", "s", "dk")).toBe("2g 4s");
  });
});
