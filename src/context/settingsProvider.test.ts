// Copyright (c) 2026 AxthrowA. All rights reserved.
import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { beforeEach, expect, it, vi } from "vitest";

const { invoke } = vi.hoisted(() => {
  // Read once, when the modules load.
  Object.assign(window, { __TAURI_INTERNALS__: {}, matchMedia: () => ({ matches: false, addEventListener() {}, removeEventListener() {} }) });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  return { invoke: vi.fn() };
});
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

import { SettingsProvider, useSettings } from "./SettingsContext";

const writes = () => invoke.mock.calls.filter(([command]) => command === "app_store_set");

/** Opens the settings over a store that answers with `read`, then changes one. */
async function change(read: () => Promise<unknown>) {
  invoke.mockImplementation((command: string) => (command === "app_store_get" ? read() : Promise.resolve(null)));
  let context!: ReturnType<typeof useSettings>;
  const Probe = () => {
    context = useSettings();
    return null;
  };
  const root = createRoot(document.createElement("div"));
  await act(async () => root.render(createElement(SettingsProvider, null, createElement(Probe))));
  await vi.waitFor(async () => {
    await act(async () => {});
    expect(context.ready).toBe(true);
  });
  await act(async () => context.update({ deviceColumns: 1 }));
  expect(context.settings.deviceColumns).toBe(1);
  await act(async () => root.unmount());
}

beforeEach(() => {
  invoke.mockReset();
  localStorage.clear();
  vi.spyOn(console, "error").mockImplementation(() => {});
});

it("writes a change to a store that was read", async () => {
  await change(async () => null);
  expect(writes()).toHaveLength(1);
  expect(writes()[0][1]).toMatchObject({ file: "settings.json", value: { deviceColumns: 1 } });
});

it("writes nothing over a store that could not be read", async () => {
  await change(() => Promise.reject(new Error("unreadable")));
  expect(writes()).toEqual([]);
});
