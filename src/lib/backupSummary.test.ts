// Copyright (c) 2026 AxthrowA. All rights reserved.
import { describe, expect, it } from "vitest";
import { changesAnything, summaryLines } from "./backupSummary";
import type { BackupSummary } from "./bridge";

const t = (key: string, options?: Record<string, unknown>) => (options ? `${key}${JSON.stringify(options)}` : key);
const empty: BackupSummary = { changed: [], kept: [], devices: [], images: 0 };

describe("summaryLines", () => {
  it("says nothing will change for an empty summary", () => {
    expect(changesAnything(empty)).toBe(false);
    expect(summaryLines(empty, t)).toEqual(["backupSummaryNothing"]);
  });

  it("lists the kept settings by their labels, each label once", () => {
    const lines = summaryLines({ ...empty, kept: ["mqttHost", "mqttPort", "apiPort", "autostart"] }, t);
    expect(lines).toEqual(["backupSummaryNothing", "backupSummaryKept: mqttTitle, apiTitle, autostart"]);
  });

  it("asks about pictures and devices even with no setting changed", () => {
    const summary = { ...empty, images: 2, devices: [" Mouse "] };
    expect(changesAnything(summary)).toBe(true);
    expect(summaryLines(summary, t)).toEqual([
      'backupSummaryImages{"count":2}',
      'backupSummaryDevices{"count":1}: \u2068Mouse\u2069',
    ]);
  });

  it("counts unknown keys and never prints them", () => {
    const lines = summaryLines({ ...empty, changed: ["theme", "someFutureSetting", "constructor", "__proto__"] }, t);
    expect(lines).toEqual(['backupSummaryChanged: tabAppearance, backupSummaryOther{"count":3}']);
  });

  it("takes bidi controls out of device names", () => {
    const [line] = summaryLines({ ...empty, devices: ["a\u2069b\u202Ec\u200Fd"] }, t);
    expect(line).toBe('backupSummaryDevices{"count":1}: \u2068abcd\u2069');
  });

  it("gives game profiles a line of their own", () => {
    expect(summaryLines({ ...empty, changed: ["gameProfiles"] }, t)).toEqual(["backupSummaryGames"]);
  });

  it("shows eight device names, the rest as a count, long and control-laden names shortened", () => {
    const devices = Array.from({ length: 10 }, (_, i) => `d${i}`);
    devices[0] = `a\nb${"x".repeat(100)}`;
    const [line] = summaryLines({ ...empty, devices }, t);
    expect(line).toContain('backupSummaryDevices{"count":10}: \u2068a b');
    expect(line).toContain("…\u2069");
    expect(line).toContain("\u2068d7\u2069");
    expect(line).not.toContain("d8");
    expect(line).toContain('backupSummaryMore{"count":2}');
    expect(line).not.toContain("\n");
  });
});
