// Copyright (c) 2026 AxthrowA. All rights reserved.
import { describe, expect, it } from "vitest";
import { arrangeCards, sanitizePinned, togglePinned, withHidden, withoutHidden } from "./deviceOrder";

const id = (card: string) => card;

describe("arrangeCards", () => {
  it("puts pinned cards first and keeps everyone's order", () => {
    const { shown } = arrangeCards(["a", "b", "c", "d"], id, ["d", "b"], {});
    expect(shown).toEqual(["b", "d", "a", "c"]);
  });

  it("takes hidden cards out, even pinned ones", () => {
    const { shown, hidden } = arrangeCards(["a", "b", "c"], id, ["b"], { b: "model:x:b", c: "" });
    expect(shown).toEqual(["a"]);
    expect(hidden).toEqual(["b", "c"]);
  });

  it("does not treat inherited object keys as hidden", () => {
    expect(arrangeCards(["toString", "constructor"], id, [], {}).hidden).toEqual([]);
  });
});

describe("pin and hide lists", () => {
  it("toggles a pin on and off", () => {
    expect(togglePinned(["a"], "b")).toEqual(["a", "b"]);
    expect(togglePinned(["a", "b"], "a")).toEqual(["b"]);
  });

  it("remembers the history key of a hidden card", () => {
    const hidden = withHidden({}, "Logitech G305", "model:logitech:g305");
    expect(hidden).toEqual({ "Logitech G305": "model:logitech:g305" });
    expect(withHidden(hidden, "Pad", null)).toEqual({ "Logitech G305": "model:logitech:g305", Pad: "" });
    expect(withoutHidden(hidden, "Logitech G305")).toEqual({});
  });

  it("reads a stored pin list defensively", () => {
    expect(sanitizePinned(null)).toEqual([]);
    expect(sanitizePinned(["a", "a", 3, "", "b"])).toEqual(["a", "b"]);
    expect(sanitizePinned(Array.from({ length: 80 }, (_, i) => `d${i}`))).toHaveLength(64);
  });
});
