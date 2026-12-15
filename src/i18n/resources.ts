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

/**
 * Colour themes. Each recolours the whole app (palettes.css) and brings its
 * own accent, which the user can still change. `swatch` draws the tile.
 */
export const PALETTES = [
  { id: "default", accent: DEFAULT_ACCENT, swatch: ["#16212e", "#0b1420"] },
  { id: "midnight", accent: "#a78bfa", swatch: ["#232044", "#0c0a1c"] },
  { id: "ember", accent: "#fb923c", swatch: ["#3a1d12", "#140b08"] },
  { id: "forest", accent: "#4ade80", swatch: ["#16301f", "#08110c"] },
  { id: "sakura", accent: "#f472b6", swatch: ["#3a1a2c", "#150b11"] },
  { id: "nord", accent: "#88c0d0", swatch: ["#3b4252", "#2a2f3a"] },
  { id: "synthwave", accent: "#22d3ee", swatch: ["#3b0f4f", "#0f2a4a"] },
  { id: "arcade", accent: "#fb7185", swatch: ["#2a1438", "#0d0b1c"] },
  { id: "carbon", accent: "#a3e635", swatch: ["#2a2a2a", "#0b0b0b"] },
  { id: "royal", accent: "#fbbf24", swatch: ["#1b2650", "#080d1c"] },
  { id: "crimson", accent: "#f87171", swatch: ["#3a1015", "#120708"] },
] as const;

export type Palette = (typeof PALETTES)[number]["id"];

/** How the statistics window draws the battery history. */
export const CHART_STYLES = ["line", "area", "bars"] as const;

export type ChartStyle = (typeof CHART_STYLES)[number];

// Grounds are drawn entirely from the theme tokens (see styles.css), so the
// list here is only the names; nothing about how they look lives in TypeScript.
export const BACKGROUNDS = ["aurora", "mesh", "grid", "plain"] as const;

export type Background = (typeof BACKGROUNDS)[number];

export const DEFAULT_BACKGROUND: Background = "aurora";

export type Locale = "tr" | "en" | "de" | "es" | "ru";
