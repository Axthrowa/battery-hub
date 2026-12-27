// Copyright (c) 2026 AxthrowA. All rights reserved.
import { describe, expect, it } from "vitest";
import { movedSettings, type CardKeys, type CardSettings } from "./cardKeys";

const keys = (identity: string, historyKey: string): CardKeys => ({ identity, historyKey });
const old = keys("Device Old", "model:device:old");
const fresh = keys("Device New", "model:device:new");

const settings: CardSettings = {
  pinnedDevices: ["Device Other", "Device Old"],
  deviceOrder: ["Device Old", "Device Other"],
  hudHidden: [],
  hiddenDevices: { "Device Old": "model:device:old", "Device Other": "" },
  mutedDevices: ["model:device:old"],
  deviceThresholds: { "model:device:old": 35, "model:device:other": 10 },
  deviceSounds: {},
  audioOverrides: { "model:device:old": "speaker" },
};

describe("movedSettings", () => {
  it("carries every choice over to the new name and leaves the other devices alone", () => {
    expect(movedSettings(settings, [[old, fresh]])).toEqual({
      pinnedDevices: ["Device Other", "Device New"],
      deviceOrder: ["Device New", "Device Other"],
      hiddenDevices: { "Device New": "model:device:new", "Device Other": "" },
      mutedDevices: ["model:device:new"],
      deviceThresholds: { "model:device:new": 35, "model:device:other": 10 },
      audioOverrides: { "model:device:new": "speaker" },
    });
  });

  it("has nothing to say once the choices were moved", () => {
    const moved = { ...settings, ...movedSettings(settings, [[old, fresh]]) };
    expect(movedSettings(moved, [[old, fresh]])).toEqual({});
  });

  it("moves the history key alone when the card keeps its name", () => {
    const rekeyed = keys("Device Old", "model:device:new");
    const patch = movedSettings(settings, [[old, rekeyed]]);
    expect(patch.pinnedDevices).toBeUndefined();
    expect(patch.hiddenDevices).toEqual({ "Device Old": "model:device:new", "Device Other": "" });
    expect(movedSettings({ ...settings, ...patch }, [[old, rekeyed]])).toEqual({});
  });

  it("does not overwrite what the new name already has", () => {
    const both = { ...settings, deviceThresholds: { "model:device:old": 35, "model:device:new": 15 } };
    expect(movedSettings(both, [[old, fresh]]).deviceThresholds).toEqual({ "model:device:new": 15 });
  });
});
