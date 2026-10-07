// Copyright (c) 2026 AxthrowA. All rights reserved.

/** How many cards can be pinned or hidden; a stored list past this is cut. */
export const ARRANGE_LIMIT = 64;

/**
 * Split the cards into those shown and those hidden, pinned ones first.
 *
 * Both groups keep the order they arrived in, so pinning moves a card to the
 * top without reshuffling the rest, and unpinning puts it back where it was.
 */
export function arrangeCards<T>(
  cards: readonly T[],
  idOf: (card: T) => string,
  pinned: readonly string[],
  hidden: Readonly<Record<string, string>>,
): { shown: T[]; hidden: T[] } {
  const pins = new Set(pinned);
  const top: T[] = [];
  const rest: T[] = [];
  const away: T[] = [];
  for (const card of cards) {
    const id = idOf(card);
    if (Object.prototype.hasOwnProperty.call(hidden, id)) away.push(card);
    else if (pins.has(id)) top.push(card);
    else rest.push(card);
  }
  return { shown: [...top, ...rest], hidden: away };
}

/** The pinned list with `id` added or taken out. */
export function togglePinned(pinned: readonly string[], id: string): string[] {
  return pinned.includes(id) ? pinned.filter((item) => item !== id) : [...pinned, id].slice(-ARRANGE_LIMIT);
}

/** Card identity to history key; the tray process matches on the key. */
export function withHidden(hidden: Readonly<Record<string, string>>, id: string, historyKey: string | null | undefined) {
  return { ...hidden, [id]: historyKey ?? "" };
}

export function withoutHidden(hidden: Readonly<Record<string, string>>, id: string) {
  const next = { ...hidden };
  delete next[id];
  return next;
}

/** Stored lists are read back defensively: strings only, no repeats, bounded. */
export function sanitizePinned(value: unknown): string[] {
  if (!Array.isArray(value)) return [];
  const out: string[] = [];
  for (const item of value) {
    if (typeof item === "string" && item && item.length <= 200 && !out.includes(item)) out.push(item);
  }
  return out.slice(-ARRANGE_LIMIT);
}
