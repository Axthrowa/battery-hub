// Copyright (c) 2026 AxthrowA. All rights reserved.
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { expect, it } from "vitest";
import { BatteryGlyph } from "./BatteryGlyph";

function glyph(percent: number | null, charging = false, online = true): HTMLElement {
  const host = document.createElement("div");
  host.innerHTML = renderToStaticMarkup(createElement(BatteryGlyph, { percent, online, charging, label: "Battery" }));
  return host.querySelector(".battery-glyph") as HTMLElement;
}

it("colours the battery up to its level, as the mini HUD does", () => {
  const tones = [100, 50, 49, 20, 19, 0].map((level) => glyph(level).dataset.tone);
  expect(tones).toEqual(["good", "good", "fair", "fair", "poor", "poor"]);
  expect(glyph(42).style.getPropertyValue("--level")).toBe("42");
  expect(glyph(42).getAttribute("aria-label")).toBe("Battery: 42%");
});

it("climbs from the level while charging, but from no more than 60%", () => {
  expect(glyph(42).hasAttribute("data-charging")).toBe(false);
  expect(glyph(42, true).hasAttribute("data-charging")).toBe(true);
  expect(glyph(42, true).style.getPropertyValue("--from")).toBe("42");
  expect(glyph(90, true).style.getPropertyValue("--from")).toBe("60");
  expect(glyph(90, true).style.getPropertyValue("--level")).toBe("90");
  expect(glyph(42, true).querySelector("i")).toBeNull(); // no white edge on the fill
});

it("stays empty and still without a level", () => {
  for (const empty of [glyph(null, true), glyph(80, true, false)]) {
    expect(empty.querySelector(".battery-glyph-level")).toBeNull();
    expect(empty.hasAttribute("data-charging")).toBe(false);
    expect(empty.getAttribute("aria-label")).toBe("Battery: —");
  }
});
