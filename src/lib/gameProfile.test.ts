// Copyright (c) 2026 AxthrowA. All rights reserved.
import { describe, expect, it } from "vitest";
import { DEFAULT_GAME_PROFILES, sanitizeGameProfiles, validExe, withRule } from "./gameProfile";

describe("game profiles", () => {
  it("starts off, with the common competitive games listed", () => {
    const profiles = sanitizeGameProfiles(undefined);
    expect(profiles.enabled).toBe(false);
    expect(profiles.rules.map((r) => r.exe)).toContain("TslGame.exe");
  });

  it("keeps stored rules within the bounds the tray enforces", () => {
    const profiles = sanitizeGameProfiles({
      enabled: true,
      desktopRateHz: 10,
      rules: [
        { exe: "C:\\Games\\x.exe", label: "x", rateHz: 4000, matchMinutes: 30 },
        { exe: "game.exe", label: " ", rateHz: 64000, matchMinutes: 0 },
        { exe: "notes.txt", label: "n", rateHz: 1000, matchMinutes: 10 },
      ],
    });
    expect(profiles.desktopRateHz).toBe(125);
    expect(profiles.rules).toEqual([{ exe: "game.exe", label: "game", rateHz: 8000, dpi: null, matchMinutes: 1 }]);
  });

  it("adds a program once, by file name only", () => {
    expect(validExe("cs2.exe")).toBe(true);
    expect(validExe("bin/cs2.exe")).toBe(false);
    const once = withRule(DEFAULT_GAME_PROFILES, "CS2.EXE");
    expect(once).toBe(DEFAULT_GAME_PROFILES);
    const added = withRule(DEFAULT_GAME_PROFILES, "Overwatch.exe");
    expect(added.rules[added.rules.length - 1]).toEqual({ exe: "Overwatch.exe", label: "Overwatch", rateHz: 4000, dpi: null, matchMinutes: 30 });
  });
});
