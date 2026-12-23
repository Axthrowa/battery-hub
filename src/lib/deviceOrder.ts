// Copyright (c) 2026 AxthrowA. All rights reserved.

/** How many cards can be pinned, hidden or put in an order; a stored list past this is cut. */
const ARRANGE_LIMIT = 64;

/**
 * Split the cards into those shown and those hidden, pinned ones first.
 *
 * Both groups follow `order`, the one the user made by dragging. Cards that
 * are not in it come after, as they arrived, so pinning moves a card to the
 * top without reshuffling the rest, and unpinning puts it back where it was.
 */
export function arrangeCards<T>(
  cards: readonly T[],
  idOf: (card: T) => string,
  pinned: readonly string[],
  hidden: Readonly<Record<string, string>>,
  order: readonly string[] = [],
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
  return { shown: [...inOrder(top, idOf, order), ...inOrder(rest, idOf, order)], hidden: away };
}

/** The cards as `order` has them, then those it does not know, as they were. */
export function inOrder<T>(cards: readonly T[], idOf: (card: T) => string, order: readonly string[]): T[] {
  const places = new Map(order.map((id, place) => [id, place]));
  const placeOf = (card: T) => places.get(idOf(card)) ?? order.length;
  return [...cards].sort((a, b) => placeOf(a) - placeOf(b));
}

/** `id` put where `other` is; the cards between them move up by one. */
export function moveTo(ids: readonly string[], id: string, other: string): string[] {
  const next = ids.filter((item) => item !== id);
  next.splice(ids.indexOf(other), 0, id);
  return next;
}

/** The order to store: the cards on screen, then the known ones that are not there now. */
export function withOrder(order: readonly string[], shown: readonly string[]): string[] {
  return [...new Set([...shown, ...order])].filter(Boolean).slice(0, ARRANGE_LIMIT);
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
