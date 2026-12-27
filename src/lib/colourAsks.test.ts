// Copyright (c) 2026 AxthrowA. All rights reserved.
import { expect, it } from "vitest";
import { ColourAsks } from "./colourAsks";

const MINUTE = 60_000;

it("asks for a model's colours once when they all arrived", () => {
  const asks = new ColourAsks();
  expect(asks.due("mouse", 0)).toBe(true);
  expect(asks.due("mouse", 0)).toBe(false);
  expect(asks.due("mouse", 600 * MINUTE)).toBe(false);
  expect(asks.due("keyboard", 0)).toBe(true);
});

it("asks again after a failed download, a few times and not at once", () => {
  const asks = new ColourAsks();
  let asked = 0;
  for (let now = 0; now < 600 * MINUTE; now += MINUTE) {
    if (!asks.due("mouse", now)) continue;
    asked += 1;
    asks.failed("mouse", now);
    expect(asks.due("mouse", now + MINUTE)).toBe(false);
  }
  expect(asked).toBe(4);
});
