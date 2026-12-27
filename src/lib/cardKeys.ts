// Copyright (c) 2026 AxthrowA. All rights reserved.
import type { Settings } from "../context/SettingsContext";

/** What a card's things are kept under: its pictures, pin and place by
 *  `identity`, its records and alert choices by `historyKey` (src-tauri/src/history.rs). */
export interface CardKeys {
  identity: string;
  historyKey: string;
}

export type CardSettings = Pick<
  Settings,
  "pinnedDevices" | "deviceOrder" | "hudHidden" | "hiddenDevices" | "mutedDevices" | "deviceThresholds" | "deviceSounds" | "audioOverrides"
>;

const has = (map: object, key: string) => Object.prototype.hasOwnProperty.call(map, key);

function inList(list: string[], from: string, to: string): string[] {
  if (from === to || !list.includes(from)) return list;
  return [...new Set(list.map((item) => (item === from ? to : item)))];
}

/** What the new key already has stays. */
function inMap<T>(map: Record<string, T>, from: string, to: string): Record<string, T> {
  if (from === to || !has(map, from)) return map;
  const { [from]: value, ...rest } = map;
  return { [to]: value, ...rest };
}

/** The settings to change when cards get other keys: only those that name one of them. */
export function movedSettings(settings: CardSettings, moves: readonly (readonly [CardKeys, CardKeys])[]): Partial<CardSettings> {
  const next = { ...settings };
  for (const [from, to] of moves) {
    for (const field of ["pinnedDevices", "deviceOrder", "hudHidden"] as const) next[field] = inList(next[field], from.identity, to.identity);
    next.mutedDevices = inList(next.mutedDevices, from.historyKey, to.historyKey);
    next.deviceThresholds = inMap(next.deviceThresholds, from.historyKey, to.historyKey);
    next.deviceSounds = inMap(next.deviceSounds, from.historyKey, to.historyKey);
    next.audioOverrides = inMap(next.audioOverrides, from.historyKey, to.historyKey);
    const hidden = inMap(next.hiddenDevices, from.identity, to.identity);
    next.hiddenDevices = hidden[to.identity] === from.historyKey ? { ...hidden, [to.identity]: to.historyKey } : hidden;
  }
  const fields = Object.keys(next) as (keyof CardSettings)[];
  return Object.fromEntries(fields.filter((field) => next[field] !== settings[field]).map((field) => [field, next[field]]));
}
