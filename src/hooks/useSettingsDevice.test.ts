// Copyright (c) 2026 AxthrowA. All rights reserved.
import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { expect, it } from "vitest";
import type { DeviceReading, DeviceSnapshot } from "../lib/bridge";
import { useSettingsDevice } from "./useSettingsDevice";

Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });

const mouse = { brandLabel: "Logitech", model: "PRO X2", product: "", deviceId: "", ok: true, present: true, percent: 80 } as DeviceReading;
const asleep = { ...mouse, ok: false, percent: null };
const MOUSE = "Logitech PRO X2";

it("keeps the window on a device that falls asleep, and closes it only when told", async () => {
  let shown: DeviceReading | null = null;
  const Probe = ({ device, id }: { device: DeviceReading | null; id: string | null }) => {
    shown = useSettingsDevice(device ? ({ devices: [device] } as DeviceSnapshot) : null, id);
    return null;
  };
  const root = createRoot(document.createElement("div"));
  const poll = (device: DeviceReading | null, id: string | null) =>
    act(async () => root.render(createElement(Probe, { device, id })));

  await poll(mouse, MOUSE);
  expect(shown).toBe(mouse);
  await poll(asleep, MOUSE);
  expect(shown).toBe(mouse);
  await poll(null, MOUSE);
  expect(shown).toBe(mouse);
  const awake = { ...mouse, percent: 79 };
  await poll(awake, MOUSE);
  expect(shown).toBe(awake);
  await poll(awake, null);
  expect(shown).toBeNull();
  await poll(asleep, MOUSE);
  expect(shown).toBeNull();
  await act(async () => root.unmount());
});
