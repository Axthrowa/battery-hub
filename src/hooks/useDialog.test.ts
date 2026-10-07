// Copyright (c) 2026 AxthrowA. All rights reserved.
import { describe, expect, it } from "vitest";
import { nextFocus } from "./useDialog";

function items(count: number) {
  return Array.from({ length: count }, () => document.createElement("button"));
}

describe("nextFocus", () => {
  it("wraps from the last control to the first, and back", () => {
    const list = items(3);
    expect(nextFocus(list, list[2], false)).toBe(list[0]);
    expect(nextFocus(list, list[0], true)).toBe(list[2]);
  });

  it("leaves Tab alone in the middle of the dialog", () => {
    const list = items(3);
    expect(nextFocus(list, list[1], false)).toBeNull();
    expect(nextFocus(list, list[1], true)).toBeNull();
  });

  it("pulls focus back in from outside", () => {
    const list = items(2);
    expect(nextFocus(list, document.body, false)).toBe(list[0]);
    expect(nextFocus(list, null, true)).toBe(list[1]);
    expect(nextFocus([], document.body, false)).toBeNull();
  });
});
