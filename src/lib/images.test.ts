// Copyright (c) 2026 AxthrowA. All rights reserved.
import { describe, expect, it } from "vitest";
import {
  CARD_TARGET,
  centredCrop,
  clampCrop,
  coverScale,
  fitZoom,
  fittedCrop,
  keepsCardBackground,
  targetFrom,
} from "./images";

const frame = (clientWidth: number, clientHeight: number) =>
  ({ clientWidth, clientHeight }) as HTMLElement;

describe("targetFrom", () => {
  it("falls back when the frame is missing or not laid out yet", () => {
    expect(targetFrom(null, CARD_TARGET)).toBe(CARD_TARGET);
    expect(targetFrom(frame(0, 0), CARD_TARGET)).toBe(CARD_TARGET);
    expect(targetFrom(frame(300, 39), CARD_TARGET)).toBe(CARD_TARGET);
  });

  it("stores twice the frame's pixels", () => {
    expect(targetFrom(frame(450, 140), CARD_TARGET)).toEqual({ width: 900, height: 280 });
  });

  it("caps the longer edge at 1400", () => {
    expect(targetFrom(frame(1000, 500), CARD_TARGET)).toEqual({ width: 1400, height: 700 });
  });
});

describe("crop geometry", () => {
  const wide = { width: 2000, height: 1000 };
  const square = { width: 500, height: 500 };

  it("covers the frame and centres the overflow", () => {
    expect(coverScale(wide, square)).toBe(0.5);
    expect(centredCrop(wide, square)).toEqual({ zoom: 1, x: -250, y: 0 });
  });

  it("fits the whole picture inside when zoomed out", () => {
    expect(fitZoom(wide, square)).toBe(0.5);
    expect(fittedCrop(wide, square)).toEqual({ zoom: 0.5, x: 0, y: 125 });
  });

  it("holds a larger picture against the edges", () => {
    // Drawn 1000 wide in a 500 frame: x may go from -500 to 0.
    expect(clampCrop({ zoom: 1, x: 40, y: 0 }, wide, square)).toEqual({ zoom: 1, x: 0, y: 0 });
    expect(clampCrop({ zoom: 1, x: -900, y: 0 }, wide, square)).toEqual({ zoom: 1, x: -500, y: 0 });
  });

  it("keeps a smaller picture inside the frame", () => {
    // Drawn 500 × 250 at half zoom: y may go from 0 to 250.
    expect(clampCrop({ zoom: 0.5, x: 0, y: -30 }, wide, square)).toEqual({ zoom: 0.5, x: 0, y: 0 });
    expect(clampCrop({ zoom: 0.5, x: 0, y: 400 }, wide, square)).toEqual({ zoom: 0.5, x: 0, y: 250 });
  });
});

describe("keepsCardBackground", () => {
  it("is true for PNG files and stored PNG or WebP cut-outs", () => {
    expect(keepsCardBackground({ type: "image/png", name: "a" })).toBe(true);
    expect(keepsCardBackground({ type: "", name: "Mouse.PNG" })).toBe(true);
    expect(keepsCardBackground({ type: "image/jpeg", name: "a.jpg" })).toBe(false);
    expect(keepsCardBackground("data:image/png;base64,AAAA")).toBe(true);
    expect(keepsCardBackground("data:image/webp;base64,AAAA")).toBe(true);
    expect(keepsCardBackground("data:image/jpeg;base64,AAAA")).toBe(false);
    expect(keepsCardBackground({ type: "image/webp", name: "a.webp" })).toBe(false);
    expect(keepsCardBackground(null)).toBe(false);
  });
});
