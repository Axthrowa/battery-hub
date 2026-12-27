// Copyright (c) 2026 AxthrowA. All rights reserved.
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import type { DeviceReading, MouseConfig } from "../lib/bridge";

const { invoke } = vi.hoisted(() => {
  // Read once, when the modules load.
  Object.assign(window, { __TAURI_INTERNALS__: {} });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  return { invoke: vi.fn() };
});
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

import { DeviceSettingsModal } from "./DeviceSettingsModal";

const button = { actuation: 5, rapidTrigger: 3, haptics: 2, maxActuation: 10, maxRapidTrigger: 5, maxHaptics: 5 };
const opened: MouseConfig = {
  target: "logitech:c54d:1",
  dpi: 800,
  stage: 0,
  stages: [800, 1600, 3200],
  dpiRanges: [[100, 3200, 50]],
  pollingHz: 1000,
  pollingChoices: [1000, 2000, 4000],
  volatile: false,
  verified: true,
  buttons: [button, button],
};
/** The mouse's own DPI button, a game profile and G HUB have each changed something. */
const moved: MouseConfig = { ...opened, dpi: 3200, stage: 2, pollingHz: 4000, buttons: [{ ...button, haptics: 4 }, button] };

let root: Root;
afterEach(() => act(async () => root.unmount()));

/** The settings window of a mouse that was read as `opened`. */
async function open() {
  invoke.mockReset();
  const host = document.createElement("div");
  root = createRoot(host);
  const read = (mouseConfig: MouseConfig) =>
    act(async () =>
      root.render(
        createElement(DeviceSettingsModal, {
          device: { brandLabel: "Logitech", model: "PRO X2", product: "PRO X2", kind: "mouse", mouseConfig } as DeviceReading,
          onClose() {},
        }),
      ),
    );
  await read(opened);
  const choices = () => [...host.querySelectorAll<HTMLButtonElement>("[role=radio]")];
  return {
    read,
    press: (label: string) => act(async () => choices().find((one) => one.textContent === label)!.click()),
    slideDpi: (value: number) =>
      act(async () => {
        const slider = host.querySelector<HTMLInputElement>("input[type=range][aria-label=DPI]")!;
        // React ignores a value set past its own setter.
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(slider, String(value));
        slider.dispatchEvent(new Event("input", { bubbles: true }));
      }),
    chosen: () => choices().filter((one) => one.getAttribute("aria-checked") === "true").map((one) => one.textContent),
    /** Presses Apply, which the mouse answers with `answer`; gives what was sent. */
    apply: async (answer: MouseConfig) => {
      invoke.mockClear();
      invoke.mockResolvedValue(answer);
      const buttons = host.querySelectorAll<HTMLButtonElement>(".mouse-apply");
      await act(async () => buttons[buttons.length - 1].click());
      return invoke.mock.calls.filter(([command]) => command === "set_mouse_setting").map(([, args]) => args.change);
    },
  };
}

it("has nothing to apply when only the mouse changed", async () => {
  const mouse = await open();
  await mouse.read(moved);
  expect(await mouse.apply(moved)).toEqual([]);
});

it("sends the choice alone, not what the window opened with", async () => {
  const mouse = await open();
  await mouse.read(moved);
  await mouse.press("2K");
  expect(await mouse.apply(moved)).toEqual([{ pollingHz: 2000 }]);
});

it("keeps a choice made before the mouse changed", async () => {
  const mouse = await open();
  await mouse.press("1600");
  await mouse.read(moved);
  expect(await mouse.apply(moved)).toEqual([{ stage: 1 }]);
});

it("keeps a DPI on the stage it was chosen for", async () => {
  const mouse = await open();
  await mouse.slideDpi(900);
  await mouse.read(moved);
  expect(await mouse.apply(moved)).toEqual([{ stage: 0, dpi: 900 }]);
});

it("shows what the mouse answered until it is read again", async () => {
  const mouse = await open();
  await mouse.press("2K");
  await mouse.apply({ ...opened, pollingHz: 2000 });
  expect(mouse.chosen()).toEqual(["2K", "800"]);
  await mouse.read(moved);
  expect(mouse.chosen()).toEqual(["4K", "3200"]);
});
