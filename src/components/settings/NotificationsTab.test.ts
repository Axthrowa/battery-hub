// Copyright (c) 2026 AxthrowA. All rights reserved.
import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import { SettingsProvider } from "../../context/SettingsContext";
import { NotificationsTab } from "./NotificationsTab";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

it("lets the same sound file be chosen again", async () => {
  const host = document.body.appendChild(document.createElement("div"));
  await act(async () => createRoot(host).render(createElement(SettingsProvider, null, createElement(NotificationsTab))));
  const input = host.querySelector<HTMLInputElement>('input[type="file"]')!;
  // The browser fires no change event while the chosen file is still there.
  const cleared = vi.fn();
  Object.defineProperty(input, "value", { set: cleared, get: () => "C:\\fakepath\\ding.wav" });
  await act(async () => input.click());
  expect(cleared).toHaveBeenCalledWith("");
});
