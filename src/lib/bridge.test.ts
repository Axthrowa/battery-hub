// Copyright (c) 2026 AxthrowA. All rights reserved.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const { invoke, listen } = vi.hoisted(() => ({ invoke: vi.fn(), listen: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen }));

type Bridge = typeof import("./bridge");

/** `isTauri` is read once, when the module loads, so each case loads it anew. */
async function loadBridge(inTauri: boolean): Promise<Bridge> {
  vi.resetModules();
  const internals = window as unknown as Record<string, unknown>;
  if (inTauri) internals.__TAURI_INTERNALS__ = {};
  else delete internals.__TAURI_INTERNALS__;
  return import("./bridge");
}

beforeEach(() => {
  invoke.mockReset();
  listen.mockReset();
  vi.spyOn(console, "error").mockImplementation(() => {});
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("outside Tauri", () => {
  it("answers commands with null and never calls into Rust", async () => {
    const bridge = await loadBridge(false);
    expect(bridge.isTauri).toBe(false);
    expect(await bridge.lastDevices()).toBeNull();
    expect(await bridge.setPollSeconds(30)).toBeNull();
    expect(await bridge.getUpdateStatus()).toBeNull();
    expect(await bridge.setNotificationSoundFile("low", [1, 2, 3])).toBeNull();
    expect(invoke).not.toHaveBeenCalled();
  });

  it("subscribes to nothing", async () => {
    const bridge = await loadBridge(false);
    const unlisten = await bridge.onEvent("devices://update", () => {});
    unlisten();
    expect(listen).not.toHaveBeenCalled();
  });
});

describe("inside Tauri", () => {
  it("passes each command its name and arguments", async () => {
    const bridge = await loadBridge(true);
    invoke.mockResolvedValue(undefined);
    await bridge.setPollSeconds(30);
    await bridge.setAutoUpdateCheck(false);
    await bridge.applyLocalization("en", { show: "Show", settings: "Settings", quit: "Quit", empty: "None" });
    expect(invoke).toHaveBeenNthCalledWith(1, "set_poll_seconds", { seconds: 30 });
    expect(invoke).toHaveBeenNthCalledWith(2, "set_auto_update_check", { enabled: false });
    expect(invoke).toHaveBeenNthCalledWith(3, "apply_localization", {
      locale: "en",
      show: "Show",
      settings: "Settings",
      quit: "Quit",
      empty: "None",
    });
  });

  it("swallows a failing background command but lets a user action reject", async () => {
    const bridge = await loadBridge(true);
    invoke.mockRejectedValue("relay down");
    expect(await bridge.lastDevices()).toBeNull();
    await expect(bridge.checkForUpdate()).rejects.toBe("relay down");
    await expect(bridge.setMouseSetting("mouse", { dpi: 800 })).rejects.toBe("relay down");
  });

  it("returns the reason a sound file was refused", async () => {
    const bridge = await loadBridge(true);
    invoke.mockRejectedValueOnce("Only WAV files can be played.");
    expect(await bridge.setNotificationSoundFile("full", [0])).toBe("Only WAV files can be played.");
    invoke.mockResolvedValueOnce(undefined);
    expect(await bridge.setNotificationSoundFile("full", null)).toBeNull();
    expect(invoke).toHaveBeenLastCalledWith("set_notification_sound_file", { kind: "full", data: null });
  });

  it("reads a missing store value as undefined", async () => {
    const bridge = await loadBridge(true);
    const store = bridge.openAppStore("settings.json");
    invoke.mockResolvedValueOnce(null);
    expect(await store.get("settings")).toBeUndefined();
    invoke.mockResolvedValueOnce({ locale: "tr" });
    expect(await store.get("settings")).toEqual({ locale: "tr" });
    expect(invoke).toHaveBeenLastCalledWith("app_store_get", { file: "settings.json", key: "settings" });
  });

  it("hands event payloads to the handler", async () => {
    const bridge = await loadBridge(true);
    const unlisten = vi.fn();
    listen.mockImplementation(async (_name: string, cb: (event: { payload: number }) => void) => {
      cb({ payload: 42 });
      return unlisten;
    });
    const seen: number[] = [];
    expect(await bridge.onEvent<number>("battery://update", (value) => seen.push(value))).toBe(unlisten);
    expect(seen).toEqual([42]);
  });
});

describe("level text", () => {
  it("marks a level inside a reported step as approximate until full", async () => {
    const { isEstimated, levelNumber } = await loadBridge(false);
    const step = { percent: 84, percentRange: [80, 100] as [number, number], full: false };
    expect(isEstimated(step)).toBe(true);
    expect(levelNumber(step)).toBe("~84");
    expect(levelNumber({ ...step, full: true })).toBe("84");
    expect(levelNumber({ percent: 84, percentRange: [84, 84], full: false })).toBe("84");
    expect(levelNumber({ percent: null, percentRange: null, full: false })).toBeNull();
  });
});

describe("holding store writes", () => {
  it("refuses every store write while held, and writes again after", async () => {
    const bridge = await loadBridge(true);
    invoke.mockResolvedValue(undefined);
    const store = bridge.openAppStore("logos.json");
    bridge.holdStoreWrites(true);
    await expect(store.set("logos", {})).rejects.toThrow();
    expect(invoke).not.toHaveBeenCalled();
    bridge.holdStoreWrites(false);
    await store.set("logos", {});
    expect(invoke).toHaveBeenCalledTimes(1);
  });
});
