// Copyright (c) 2026 AxthrowA. All rights reserved.
import { describe, expect, it } from "vitest";
import type { DeviceReading } from "./bridge";
import { hasDeviceSettings } from "./capabilities";
import { deviceIdentity } from "./identity";
import { imageKey } from "./imageMap";
import rules from "./hudRules.json";

// The native HUD (src-tauri/src/hud.rs) runs the same cases.
describe("rules shared with the native HUD", () => {
  it("names a device and its picture key the same way", () => {
    for (const { device, name, key } of rules.names) {
      expect(deviceIdentity(device as DeviceReading)).toBe(name);
      expect(imageKey(name)).toBe(key);
    }
  });

  it("agrees on which devices have settings", () => {
    for (const { device, has } of rules.settings) {
      expect(hasDeviceSettings({ mouseConfig: undefined, firmware: null, historyKey: null, ...device } as Parameters<typeof hasDeviceSettings>[0])).toBe(has);
    }
  });
});
