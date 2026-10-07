// Copyright (c) 2026 AxthrowA. All rights reserved.
import { describe, expect, it } from "vitest";
import { acceleratorFrom } from "./shortcut";

const press = (code: string, mods: Partial<Record<"ctrlKey" | "altKey" | "shiftKey" | "metaKey", boolean>> = {}) => ({
  code,
  ctrlKey: false,
  altKey: false,
  shiftKey: false,
  metaKey: false,
  ...mods,
});

describe("acceleratorFrom", () => {
  it("names modifiers then the physical key", () => {
    expect(acceleratorFrom(press("KeyB", { ctrlKey: true, altKey: true }))).toBe("Ctrl+Alt+B");
    expect(acceleratorFrom(press("Digit7", { shiftKey: true, metaKey: true }))).toBe("Shift+Super+7");
    expect(acceleratorFrom(press("F9", { altKey: true }))).toBe("Alt+F9");
    expect(acceleratorFrom(press("ArrowUp", { ctrlKey: true }))).toBe("Ctrl+ArrowUp");
  });

  it("waits while only modifiers are down", () => {
    expect(acceleratorFrom(press("ControlLeft", { ctrlKey: true }))).toBeNull();
    expect(acceleratorFrom(press("AltRight", { ctrlKey: true, altKey: true }))).toBeNull();
  });

  it("refuses a key without a modifier", () => {
    expect(acceleratorFrom(press("KeyB"))).toBeNull();
  });
});
