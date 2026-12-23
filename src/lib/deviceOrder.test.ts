// Copyright (c) 2026 AxthrowA. All rights reserved.
import { describe, expect, it } from "vitest";
import { arrangeCards, inOrder, moveTo, sanitizePinned, togglePinned, withHidden, withOrder, withoutHidden } from "./deviceOrder";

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

describe("the user's own order", () => {
  it("is followed inside the pinned cards and inside the rest", () => {
    const { shown } = arrangeCards(["a", "b", "c", "d", "e"], id, ["b", "d"], {}, ["e", "d", "a", "b"]);
    expect(shown).toEqual(["d", "b", "e", "a", "c"]);
  });

  it("leaves new cards at the end, as they came", () => {
    expect(inOrder(["new", "b", "newer", "a"], id, ["a", "gone", "b"])).toEqual(["a", "b", "new", "newer"]);
  });

  it("puts a card where the other one is, both ways", () => {
    expect(moveTo(["a", "b", "c", "d"], "a", "c")).toEqual(["b", "c", "a", "d"]);
    expect(moveTo(["a", "b", "c", "d"], "d", "b")).toEqual(["a", "d", "b", "c"]);
  });

  it("leaves pinned, hidden and absent cards their places", () => {
    const all = ["a", "b", "c", "d"];
    // d is pinned, and a dragged over c.
    const order = withOrder([], all, ["d", "b", "c", "a"], ["d"]);
    expect(order).toEqual(["b", "c", "a", "d"]);
    expect(arrangeCards(all, id, ["d"], {}, order).shown).toEqual(["d", "b", "c", "a"]);
    expect(arrangeCards(all, id, [], {}, order).shown).toEqual(["b", "c", "a", "d"]);
    // x is away, b hidden, and n new.
    expect(withOrder(["a", "x", "b", "c"], ["a", "b", "c", "n"], ["n", "a", "c"], [])).toEqual(["n", "x", "b", "a", "c"]);
  });

  it("gives no place to a card that vanished while dragging", () => {
    expect(withOrder([], ["a", "b", "c"], ["x", "c", "a", "b"], [])).toEqual(["c", "a", "b"]);
  });

  it("drops the absent ones first when the list is full", () => {
    const gone = Array.from({ length: 64 }, (_, i) => `d${i}`);
    expect(withOrder(gone, ["a", "b"], ["b", "a"], [])).toEqual(["b", "a"]);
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
