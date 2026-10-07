// Copyright (c) 2026 AxthrowA. All rights reserved.
import { describe, expect, it } from "vitest";
import type { DeviceReading, DeviceSnapshot } from "./bridge";
import { rememberCharge, visibleDevices, type ChargeMemory } from "./chargeMemory";
import { previewDevices } from "./previewDevices";

function aDevice(): DeviceReading {
  return previewDevices().devices[0];
}

describe("rememberCharge", () => {
  it("keeps the last charge record when a poll arrives without one", () => {
    const memory = new Map<string, ChargeMemory>();
    const withHistory = { ...aDevice(), fullChargedAtMs: 1_000, consumedPercent: 12 };
    expect(rememberCharge(withHistory, memory)).toBe(withHistory);
    const bare = { ...aDevice(), fullChargedAtMs: null, consumedPercent: null };
    const shown = rememberCharge(bare, memory);
    expect(shown.fullChargedAtMs).toBe(1_000);
    expect(shown.consumedPercent).toBe(12);
  });

  it("leaves a device it has never seen alone", () => {
    const bare = { ...aDevice(), fullChargedAtMs: null };
    expect(rememberCharge(bare, new Map())).toBe(bare);
  });
});

describe("visibleDevices", () => {
  it("shows answered or present devices only", () => {
    const base = aDevice();
    const snapshot = {
      devices: [
        { ...base, ok: true, present: false },
        { ...base, ok: false, present: true },
        { ...base, ok: false, present: false },
      ],
    } as DeviceSnapshot;
    expect(visibleDevices(snapshot)).toHaveLength(2);
    expect(visibleDevices(null)).toEqual([]);
  });
});
