// Copyright (c) 2026 AxthrowA. All rights reserved.
import { STANDARD_RATES } from "./pollingRate";

/** Game profiles: the mouse's report rate per game, and the warning before a
 *  match. The tray process applies them (`src-tauri/src/game_profile.rs`). */

export interface GameRule {
  /** The game's executable file name, any case, e.g. `TslGame.exe`. */
  exe: string;
  label: string;
  rateHz: number;
  /** How long one match usually runs. */
  matchMinutes: number;
}

export interface GameProfiles {
  /** Off until turned on: it writes to the mouse. */
  enabled: boolean;
  /** The rate after a game; null puts back what the mouse had. */
  desktopRateHz: number | null;
  rules: GameRule[];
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
  matchMinutes: number;
  estimates: GameEstimate[];
}

export interface GameStatus {
  active: ActiveGame | null;
  /** The program last in front, offered as a new rule. */
  lastForeground: string | null;
}

/** Rates offered for a game: the standard ones from 500 Hz up. */
export const RATE_CHOICES = STANDARD_RATES.filter((hz) => hz >= 500);
const MAX_RULES = 40;

const rule = (exe: string, label: string, matchMinutes: number): GameRule => ({
  exe,
  label,
  rateHz: 4000,
  matchMinutes,
});

/** The only copy of the default list: the tray starts empty and takes the
 *  rules from here when the window sends them. */
export const DEFAULT_GAME_PROFILES: GameProfiles = {
  enabled: false,
  desktopRateHz: null,
  rules: [
    rule("TslGame.exe", "PUBG: BATTLEGROUNDS", 30),
    rule("cod.exe", "Call of Duty", 25),
    rule("cs2.exe", "Counter-Strike 2", 40),
    rule("VALORANT-Win64-Shipping.exe", "VALORANT", 35),
    rule("FortniteClient-Win64-Shipping.exe", "Fortnite", 25),
    rule("r5apex.exe", "Apex Legends", 20),
  ],
};

export function validExe(exe: string): boolean {
  return exe.length <= 80 && /\.exe$/i.test(exe) && !/[\\/:]/.test(exe);
}

const clamp = (value: unknown, low: number, high: number, fallback: number) =>
  typeof value === "number" && Number.isFinite(value) ? Math.min(high, Math.max(low, Math.round(value))) : fallback;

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
            matchMinutes: clamp(r.matchMinutes, 1, 240, 30),
          };
        })
    : DEFAULT_GAME_PROFILES.rules;
  return {
    enabled: raw.enabled === true,
    desktopRateHz: raw.desktopRateHz == null ? null : clamp(raw.desktopRateHz, 125, 8000, 1000),
    rules,
  };
}

/** A new rule for a program, unless it is already listed. */
export function withRule(profiles: GameProfiles, exe: string): GameProfiles {
  if (!validExe(exe) || profiles.rules.some((r) => r.exe.toLowerCase() === exe.toLowerCase())) return profiles;
  return { ...profiles, rules: [...profiles.rules, rule(exe, exe.replace(/\.exe$/i, ""), 30)].slice(0, MAX_RULES) };
}
