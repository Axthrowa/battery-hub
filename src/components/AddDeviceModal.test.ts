// Copyright (c) 2026 AxthrowA. All rights reserved.
import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import { AddDeviceModal } from "./AddDeviceModal";
import { addLearnedDevice, type DeviceCandidate } from "../lib/bridge";

const candidate = {
  id: "1234:5678",
  name: "Desk",
  vendorId: 0x1234,
  productId: 0x5678,
  automatic: false,
  added: false,
  values: [{ percent: 80, usagePage: 0xff00, usage: 1, interface: 1, reportId: 1, byteOffset: 2 }],
} as unknown as DeviceCandidate;

vi.mock("../lib/bridge", async (original) => ({
  ...(await original<typeof import("../lib/bridge")>()),
  learnedDevices: vi.fn(async () => []),
  deviceReportCanSend: vi.fn(async () => false),
  requestRefresh: vi.fn(async () => null),
  scanDevices: vi.fn(async () => [candidate]),
  addLearnedDevice: vi.fn(),
}));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const host = document.body.appendChild(document.createElement("div"));
const root = createRoot(host);
afterEach(() => act(async () => root.render(null)));

const press = (label: string) =>
  act(async () => [...host.querySelectorAll("button")].find((button) => button.textContent === label)?.click());

async function openAndAdd() {
  const nothing = async () => {};
  await act(async () =>
    root.render(
      createElement(AddDeviceModal, {
        open: true,
        onClose: () => {},
        monitored: [],
        logoFor: () => undefined,
        onPickLogo: nothing,
        onClearLogo: nothing,
        onRename: nothing,
      }),
    ),
  );
  await press("scan");
  await press("add");
}

it("says so when a device could not be added, and lets the user try again", async () => {
  vi.mocked(addLearnedDevice).mockRejectedValue("Too many taught devices");
  await openAndAdd();
  expect(host.textContent).toContain("deviceSaveFailed");
  expect(host.textContent).not.toContain("alreadyAdded");
});

it("marks a device as added once it was", async () => {
  vi.mocked(addLearnedDevice).mockResolvedValue({ devices: [], renamed: null });
  await openAndAdd();
  expect(host.textContent).toContain("alreadyAdded");
  expect(host.textContent).not.toContain("deviceSaveFailed");
});
