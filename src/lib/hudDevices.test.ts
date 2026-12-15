// Copyright (c) 2026 AxthrowA. All rights reserved.
import { describe, expect, it } from "vitest";
import { hudDevices } from "./hudDevices";

const devices = [
  { id: "mouse", percent: 78 },
  { id: "keyboard", percent: 16 },
  { id: "headset", percent: null },
  { id: "speaker", percent: 84 },
];
const id = (device: { id: string }) => device.id;

describe("hudDevices", () => {
  it("keeps the dashboard's order less the devices left out", () => {
    expect(hudDevices(devices, id, ["keyboard"], "all").map(id)).toEqual(["mouse", "headset", "speaker"]);
  });

  it("shows only the lowest measured battery", () => {
    expect(hudDevices(devices, id, [], "lowest").map(id)).toEqual(["keyboard"]);
    expect(hudDevices(devices, id, ["keyboard"], "lowest").map(id)).toEqual(["mouse"]);
  });

  it("shows one device at a time in turn", () => {
    expect([0, 1, 2, 3].map((turn) => hudDevices(devices, id, ["headset"], "cycle", turn).map(id))).toEqual([
      ["mouse"],
      ["keyboard"],
      ["speaker"],
      ["mouse"],
    ]);
    expect(hudDevices([], id, [], "cycle", 3)).toEqual([]);
  });

  it("falls back to the first device when none reports a level", () => {
    expect(hudDevices([{ id: "a", percent: null }, { id: "b", percent: null }], id, [], "lowest").map(id)).toEqual(["a"]);
    expect(hudDevices([], id, [], "lowest")).toEqual([]);
  });
});
