// Copyright (c) 2026 AxthrowA. All rights reserved.
// The strings are in ./lang/<locale>.ts; this file holds the settings lists.

export const POLL_OPTIONS = [10, 30, 60, 300] as const;

// Accents are stored as one hex and used on both grounds — the light theme
// darkens what it is given (see styles.css), so these are chosen to stay
// legible after that rather than to look their best on the dark panel alone.
export const ACCENTS = [
  { id: "teal", value: "#5eead4" },
  { id: "green", value: "#7fe081" },
  { id: "blue", value: "#7cc4fa" },
  { id: "violet", value: "#b8a6fb" },
  { id: "rose", value: "#fb9ab4" },
  { id: "amber", value: "#fbc46a" },
] as const;

export const DEFAULT_ACCENT = ACCENTS[0].value;

// Grounds are drawn entirely from the theme tokens (see styles.css), so the
// list here is only the names; nothing about how they look lives in TypeScript.
export const BACKGROUNDS = ["aurora", "mesh", "grid", "plain"] as const;

export type Background = (typeof BACKGROUNDS)[number];

export const DEFAULT_BACKGROUND: Background = "aurora";

export type Locale = "tr" | "en" | "de" | "es" | "ru";
