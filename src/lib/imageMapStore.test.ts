// Copyright (c) 2026 AxthrowA. All rights reserved.
import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { beforeEach, expect, it, vi } from "vitest";

const { invoke } = vi.hoisted(() => {
  // Read once, when the modules load.
  Object.assign(window, { __TAURI_INTERNALS__: {} });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  return { invoke: vi.fn() };
});
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

import { useImageMap } from "./imageMap";

/** Adds a picture over a store that answers with `read`; returns what was written to the store. */
async function addOver(read: () => Promise<unknown>) {
  invoke.mockImplementation((command: string) => (command === "app_store_get" ? read() : Promise.resolve(null)));
  let pictures!: ReturnType<typeof useImageMap>;
  const Probe = () => {
    pictures = useImageMap("card-images.json", "cardImages");
    return null;
  };
  const root = createRoot(document.createElement("div"));
  await act(async () => root.render(createElement(Probe)));
  expect(pictures.ready).toBe(true);
  await act(async () => pictures.setImage("New", "picture"));
  expect(pictures.imageFor("New")).toBe("picture");
  await act(async () => root.unmount());
  return invoke.mock.calls.filter(([command]) => command === "app_store_set").map(([, args]) => args.value);
}

beforeEach(() => {
  invoke.mockReset();
  localStorage.clear();
  vi.spyOn(console, "error").mockImplementation(() => {});
});

it("adds a picture to the stored ones", async () => {
  expect(await addOver(async () => ({ old: "kept" }))).toEqual([{ old: "kept", new: "picture" }]);
});

it("does not write over pictures it could not read", async () => {
  expect(await addOver(() => Promise.reject(new Error("locked")))).toEqual([]);
});
