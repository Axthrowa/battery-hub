// Copyright (c) 2026 AxthrowA. All rights reserved.
import { STANDARD_RATES } from "./pollingRate";

/** Game profiles: the mouse's report rate and DPI per game, and the warning
 *  before a match. The tray process applies them (`src-tauri/src/game_profile.rs`). */

export interface GameRule {
  /** The game's executable file name, any case, e.g. `TslGame.exe`. */
  exe: string;
  label: string;
  rateHz: number;
  /** DPI in this game; null leaves the mouse's own. */
  dpi: number | null;
  /** How long one match usually runs. */
  matchMinutes: number;
}

export interface GameProfiles {
  /** Off until turned on: it writes to the mouse. */
  enabled: boolean;
  /** The rate and DPI after a game; null puts back what the mouse had. */
  desktopRateHz: number | null;
  desktopDpi: number | null;
  rules: GameRule[];
  /** Treat any program run from a game library (Steam, Epic, Riot, …) as a game. */
  autoDetect: boolean;
  /** The profile a detected game gets until it has its own. */
  autoRateHz: number;
  autoDpi: number | null;
  /** Executables the user said are not games. */
  ignored: string[];
}

export interface GameEstimate {
  name: string;
  historyKey: string | null;
  rateHz: number | null;
  minutes: number;
  guessed: boolean;
  /** Will not last the match. */
  short: boolean;
}

export interface ActiveGame {
  label: string;
  exe: string;
  rateHz: number;
  dpi: number | null;
  matchMinutes: number;
  estimates: GameEstimate[];
}

export interface GameStatus {
  active: ActiveGame | null;
  /** The program last in front, offered as a new rule. */
  lastForeground: string | null;
  /** Games found on their own. */
  detected: string[];
}

/** Rates offered for a game: the standard ones from 500 Hz up. */
export const RATE_CHOICES = STANDARD_RATES.filter((hz) => hz >= 500);
export const DPI_MIN = 50;
export const DPI_MAX = 50_000;
export const MAX_RULES = 40;
export const MAX_IGNORED = 100;

const rule = (exe: string, label: string, matchMinutes: number): GameRule => ({
  exe,
  label,
  rateHz: 4000,
  dpi: null,
  matchMinutes,
});

/** The only copy of the default list: the tray starts empty and takes the
 *  rules from here when the window sends them. */
export const DEFAULT_GAME_PROFILES: GameProfiles = {
  enabled: false,
  desktopRateHz: null,
  desktopDpi: null,
  rules: [
    rule("TslGame.exe", "PUBG: BATTLEGROUNDS", 30),
    rule("cod.exe", "Call of Duty", 25),
    rule("cs2.exe", "Counter-Strike 2", 40),
    rule("VALORANT-Win64-Shipping.exe", "VALORANT", 35),
    rule("FortniteClient-Win64-Shipping.exe", "Fortnite", 25),
    rule("r5apex.exe", "Apex Legends", 20),
  ],
  autoDetect: true,
  autoRateHz: 4000,
  autoDpi: null,
  ignored: [],
};

export function validExe(exe: string): boolean {
  return exe.length <= 80 && /\.exe$/i.test(exe) && !/[\\/:]/.test(exe);
}

const clamp = (value: unknown, low: number, high: number, fallback: number) =>
  typeof value === "number" && Number.isFinite(value) ? Math.min(high, Math.max(low, Math.round(value))) : fallback;

/** A DPI value, or null for "leave it". */
export function dpiOrNull(value: unknown): number | null {
  return typeof value === "number" && Number.isFinite(value) && value > 0 ? clamp(value, DPI_MIN, DPI_MAX, 800) : null;
}

/** What was stored, kept within the bounds the tray also enforces. */
export function sanitizeGameProfiles(value: unknown): GameProfiles {
  if (!value || typeof value !== "object") return DEFAULT_GAME_PROFILES;
  const raw = value as Record<string, unknown>;
  const rules = Array.isArray(raw.rules)
    ? raw.rules
        .filter((r): r is Record<string, unknown> => !!r && typeof r === "object")
        .filter((r) => typeof r.exe === "string" && validExe(r.exe))
        .slice(0, MAX_RULES)
        .map((r) => {
          const exe = r.exe as string;
          const label = typeof r.label === "string" ? r.label.trim().slice(0, 60) : "";
          return {
            exe,
            label: label || exe.replace(/\.exe$/i, ""),
            rateHz: clamp(r.rateHz, 125, 8000, 4000),
            dpi: dpiOrNull(r.dpi),
            matchMinutes: clamp(r.matchMinutes, 1, 240, 30),
          };
        })
    : DEFAULT_GAME_PROFILES.rules;
  const ignored = Array.isArray(raw.ignored)
    ? raw.ignored.filter((exe): exe is string => typeof exe === "string" && validExe(exe)).slice(0, MAX_IGNORED)
    : [];
  return {
    enabled: raw.enabled === true,
    desktopRateHz: raw.desktopRateHz == null ? null : clamp(raw.desktopRateHz, 125, 8000, 1000),
    desktopDpi: dpiOrNull(raw.desktopDpi),
    rules,
    autoDetect: raw.autoDetect !== false,
    autoRateHz: clamp(raw.autoRateHz, 125, 8000, 4000),
    autoDpi: dpiOrNull(raw.autoDpi),
    ignored,
  };
}

/** A new rule for a program, unless it is already listed or the list is full. A detected game
 *  starts from the automatic profile. */
export function withRule(profiles: GameProfiles, exe: string, fromAuto = false): GameProfiles {
  if (profiles.rules.length >= MAX_RULES) return profiles;
  if (!validExe(exe) || profiles.rules.some((r) => r.exe.toLowerCase() === exe.toLowerCase())) return profiles;
  const added = rule(exe, exe.replace(/\.exe$/i, ""), 30);
  if (fromAuto) {
    added.rateHz = profiles.autoRateHz;
    added.dpi = profiles.autoDpi;
  }
  return { ...profiles, rules: [...profiles.rules, added] };
}

/** Mark a program as not a game, so detection leaves it alone; a full list stays as it is. */
export function withIgnored(profiles: GameProfiles, exe: string): GameProfiles {
  if (profiles.ignored.length >= MAX_IGNORED) return profiles;
  if (!validExe(exe) || profiles.ignored.some((e) => e.toLowerCase() === exe.toLowerCase())) return profiles;
  return { ...profiles, ignored: [...profiles.ignored, exe] };
}
