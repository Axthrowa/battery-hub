// Copyright (c) 2026 AxthrowA. All rights reserved.
import { describe, expect, it } from "vitest";
import { deviceCapabilities, hasDeviceSettings } from "./capabilities";

const base = { mouseConfig: undefined, firmware: null, kind: "device" as const, historyKey: "k" };

describe("deviceCapabilities", () => {
  it("offers only what the device answered", () => {
    expect(hasDeviceSettings(base)).toBe(false);
    expect(deviceCapabilities({ ...base, firmware: "MPM 42.00.B0011" })).toEqual({ mouse: false, firmware: true, audio: false });
    expect(deviceCapabilities({ ...base, kind: "headset" }).audio).toBe(true);
    expect(deviceCapabilities({ ...base, brandLabel: "Logitech" }).firmware).toBe(true);
    expect(deviceCapabilities({ ...base, brandLabel: "Aula" }).firmware).toBe(false);
  });

  it("does not offer audio for a headset with no history key yet", () => {
    expect(hasDeviceSettings({ ...base, kind: "headset", historyKey: null })).toBe(false);
  });
});
