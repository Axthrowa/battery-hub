// Copyright (c) 2026 AxthrowA. All rights reserved.
import { expect, it } from "vitest";
import { levelColor, levelTone } from "./batteryLevel";

it("changes tone and colour at the same levels", () => {
  const levels = [100, 50, 49, 20, 19, 0];
  expect(levels.map((level) => levelTone(level))).toEqual(["good", "good", "fair", "fair", "poor", "poor"]);
  expect(levels.map((level) => levelColor(level, true))).toEqual(["#00e676", "#00e676", "#ffb300", "#ffb300", "#ff1744", "#ff1744"]);
  expect([levelColor(null, true), levelColor(80, false)]).toEqual(["#4b5563", "#4b5563"]);
});
