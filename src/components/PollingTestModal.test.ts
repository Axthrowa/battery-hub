// Copyright (c) 2026 AxthrowA. All rights reserved.
import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import { PollingTestModal } from "./PollingTestModal";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

it("leaves the keys that work the dialog alone while it tests a keyboard", async () => {
  const onClose = vi.fn();
  const host = document.body.appendChild(document.createElement("div"));
  await act(async () => createRoot(host).render(createElement(PollingTestModal, { open: true, onClose })));
  await act(async () => host.querySelectorAll<HTMLButtonElement>('[role="tab"]')[1].click());

  const press = (key: string) => {
    const event = new KeyboardEvent("keydown", { key, code: key, bubbles: true, cancelable: true });
    act(() => void document.activeElement?.dispatchEvent(event));
    return event.defaultPrevented;
  };
  expect(press("a")).toBe(true);
  expect(press("Enter")).toBe(false);
  expect(onClose).not.toHaveBeenCalled();
  press("Escape");
  expect(onClose).toHaveBeenCalledOnce();
});
