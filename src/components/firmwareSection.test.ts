// Copyright (c) 2026 AxthrowA. All rights reserved.
import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import type { DeviceReading } from "../lib/bridge";

const { invoke } = vi.hoisted(() => {
  // Read once, when the modules load.
  Object.assign(window, { __TAURI_INTERNALS__: {} });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  return { invoke: vi.fn() };
});
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

import { DeviceSettingsModal } from "./DeviceSettingsModal";

const device = { brandLabel: "Logitech", productId: 1, model: "PRO X2", product: "PRO X2", firmware: "1.0", vendorId: 0x046d } as DeviceReading;
const ghub = { available: "1.1", blocker: "BLOCKER_NONE", state: "STATE_READY" };

/** Presses Update, which Rust refuses with `reason`; gives how often the status was asked for, and the text shown. */
async function refused(reason: string) {
  invoke.mockReset();
  invoke.mockImplementation((command: string) =>
    command === "start_firmware_update" ? Promise.reject(reason) : Promise.resolve({ vendorApp: "Logitech G HUB", ghub }),
  );
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  await act(async () => root.render(createElement(DeviceSettingsModal, { device, onClose() {} })));
  const buttons = [...host.querySelectorAll<HTMLButtonElement>(".mouse-apply")];
  await act(async () => buttons[buttons.length - 1].click());
  expect(invoke).toHaveBeenCalledWith("start_firmware_update", expect.anything());
  const text = host.textContent;
  await act(async () => root.unmount());
  return { asked: invoke.mock.calls.filter(([command]) => command === "firmware_status").length, text };
}

it("asks for the status again after a start that failed", async () => {
  const { asked, text } = await refused("another update");
  expect(asked).toBe(2);
  expect(text).toContain("another update");
});

it("leaves the status as it is after a cancelled question", async () => {
  const { asked, text } = await refused("cancelled");
  expect(asked).toBe(1);
  expect(text).not.toContain("cancelled");
});
