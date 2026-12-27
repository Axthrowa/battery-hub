// Copyright (c) 2026 AxthrowA. All rights reserved.
import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterAll, beforeAll, expect, it, vi } from "vitest";
import { EVENT_DEVICES, type DeviceSnapshot } from "../lib/bridge";
import { useDeviceStream } from "./useDeviceStream";

const tray = vi.hoisted(() => ({ send: new Map<string, (value: unknown) => void>(), cached: null as unknown }));

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(async () => undefined) }));
vi.mock("../lib/bridge", async (original) => ({
  ...(await original<typeof import("../lib/bridge")>()),
  isTauri: true,
  lastReading: async () => null,
  lastDevices: async () => tray.cached,
  onEvent: async (name: string, handler: (value: unknown) => void) => {
    tray.send.set(name, handler);
    return () => undefined;
  },
}));

const snapshot = (percent: number, updatedAtMs: number) =>
  ({ devices: [], online: [], updatedAtMs, primary: { percent, updatedAtMs } }) as unknown as DeviceSnapshot;

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const root = createRoot(document.createElement("div"));
let shown: ReturnType<typeof useDeviceStream>;
function Probe() {
  shown = useDeviceStream();
  return null;
}

const HOUR = 3_600_000;
const now = Date.now();
beforeAll(() => {
  tray.cached = snapshot(80, now + HOUR);
  return act(async () => root.render(createElement(Probe)));
});
afterAll(() => act(async () => root.unmount()));

it("follows the tray after the clock was set back", async () => {
  expect(shown.reading?.percent).toBe(80);
  expect(shown.refreshing).toBe(true);
  await act(async () => tray.send.get(EVENT_DEVICES)?.(snapshot(42, Date.now() + 1000)));
  expect(shown.reading?.percent).toBe(42);
  expect(shown.devices?.updatedAtMs).toBeLessThan(now + HOUR);
  expect(shown.refreshing).toBe(false);
});

it("does not let a slow cached answer replace a newer event", async () => {
  tray.cached = snapshot(99, now - HOUR);
  await act(async () => window.dispatchEvent(new Event("focus")));
  expect(shown.reading?.percent).toBe(42);
});
