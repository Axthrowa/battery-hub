// Copyright (c) 2026 AxthrowA. All rights reserved.
import { describe, expect, it } from "vitest";
import { sensorChange } from "./mouseDpi";

describe("the change sent to a mouse", () => {
  const staged = { dpi: 800, stage: 0, stages: [800, 1600], pollingHz: 1000 };

  it("names the stage a DPI is for, even when it looks unchanged", () => {
    // The mouse's own button may have moved the stage since it was read.
    expect(sensorChange(staged, { stage: 0, dpi: 900, rate: 1000 })).toEqual({ stage: 0, dpi: 900 });
  });

  it("leaves out what the mouse already has", () => {
    expect(sensorChange(staged, { stage: 0, dpi: 800, rate: 1000 })).toEqual({});
    expect(sensorChange(staged, { stage: 1, dpi: 1600, rate: 500 })).toEqual({ stage: 1, pollingHz: 500 });
  });

  it("sends no stage to a mouse without any", () => {
    const plain = { dpi: 800, stage: null, stages: [], pollingHz: 1000 };
    expect(sensorChange(plain, { stage: null, dpi: 900, rate: 1000 })).toEqual({ dpi: 900 });
  });
});
