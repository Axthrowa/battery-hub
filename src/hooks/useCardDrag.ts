// Copyright (c) 2026 AxthrowA. All rights reserved.
import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent, type PointerEvent, type RefObject } from "react";
import { moveTo } from "../lib/deviceOrder";

/** How far the mouse goes before a press on a card is a drag. */
const START_PX = 6;
/** Near the top or bottom of the list a drag scrolls it. */
const EDGE_PX = 48;
const SCROLL_PX_PER_MS = 0.6;
const MOVE_MS = 180;
/** What does something of its own when it is pressed. */
const OWN_USE = "button, a, input, select, textarea, [role=menu]";
const STEPS: Record<string, -1 | 1> = { ArrowUp: -1, ArrowLeft: -1, ArrowDown: 1, ArrowRight: 1 };

interface CardDrag {
  gridRef: RefObject<HTMLElement | null>;
  /** The part that scrolls. */
  frameRef: RefObject<HTMLElement | null>;
  /** Card identities as they are shown, each once: two devices of one model move together. */
  ids: string[];
  /** Whether one card may take the place of another. */
  mayReplace: (id: string, other: string) => boolean;
  /** The new order, and the card that was moved. */
  onArrange: (ids: string[], moved: string) => void;
}

/** Where the layout has a card, without the shift a drag or an animation gives it. */
function place(card: HTMLElement, grid: HTMLElement) {
  const box = grid.getBoundingClientRect();
  const inside = card.offsetParent === grid;
  return {
    left: box.left + card.offsetLeft - (inside ? 0 : grid.offsetLeft),
    top: box.top + card.offsetTop - (inside ? 0 : grid.offsetTop),
  };
}

/**
 * Cards moved with the mouse, or with Alt and an arrow key from inside a card.
 *
 * Pointer events, because the window takes the browser's own drag and drop for
 * files. While a card is dragged, `order` is the order to draw; else it is null.
 */
export function useCardDrag({ gridRef, frameRef, ids, mayReplace, onArrange }: CardDrag) {
  // An object, so that every drop is drawn, also one that changes nothing.
  const [{ order }, draw] = useState<{ order: string[] | null }>({ order: null });
  const latest = useRef({ ids, mayReplace, onArrange });
  useLayoutEffect(() => {
    latest.current = { ids, mayReplace, onArrange };
  });
  /** Where each card was drawn before the change that is about to be drawn. */
  const before = useRef<Map<Element, DOMRect> | null>(null);
  const follow = useRef<(() => void) | null>(null);
  const cancel = useRef<(() => void) | null>(null);
  useEffect(() => () => cancel.current?.(), []);

  const remember = (grid: HTMLElement) => {
    // From here on a card put in another place does not play its entrance again.
    grid.dataset.arranged = "";
    before.current = new Map([...grid.children].map((card) => [card, card.getBoundingClientRect()]));
  };

  useLayoutEffect(() => {
    const grid = gridRef.current;
    const from = before.current;
    before.current = null;
    if (!grid || !from) return;
    follow.current?.();
    if (window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    for (const card of grid.children) {
      const old = from.get(card);
      if (!(card instanceof HTMLElement) || !old || "dragging" in card.dataset) continue;
      const now = place(card, grid);
      const [x, y] = [old.left - now.left, old.top - now.top];
      if (Math.abs(x) + Math.abs(y) < 1) continue;
      card.animate([{ translate: `${x}px ${y}px` }, { translate: "0px 0px" }], { duration: MOVE_MS, easing: "ease-out" });
    }
  });

  const onPointerDown = (event: PointerEvent<HTMLElement>) => {
    const grid = gridRef.current;
    const target = event.target as Element;
    const card = target.closest<HTMLElement>("[data-card]");
    const id = card?.dataset.card;
    // A finger scrolls the list.
    if (!grid || !card || !id || event.button !== 0 || event.pointerType === "touch" || target.closest(OWN_USE)) return;
    cancel.current?.();

    const pointer = event.pointerId;
    const start = { x: event.clientX, y: event.clientY };
    const at = { ...start };
    const home = place(card, grid);
    const grip = { x: start.x - home.left, y: start.y - home.top };
    let now = latest.current.ids;
    let dragging = false;
    let frame = 0;
    let drawnAt = 0;
    let over: Element | undefined;
    let changedAt = { x: Infinity, y: Infinity };

    const shift = () => {
      const spot = place(card, grid);
      card.style.translate = `${at.x - grip.x - spot.left}px ${at.y - grip.y - spot.top}px`;
    };
    const step = (time: number) => {
      frame = requestAnimationFrame(step);
      // By time, not by frame: screens draw 60 to 240 frames a second.
      const by = Math.min(Math.max(time - drawnAt, 0), 50) * SCROLL_PX_PER_MS;
      drawnAt = time;
      const list = frameRef.current;
      if (list) {
        const box = list.getBoundingClientRect();
        if (at.y < box.top + EDGE_PX) list.scrollTop -= by;
        // The dragged card itself makes the list longer; the grid is where it ends.
        else if (at.y > box.bottom - EDGE_PX && grid.getBoundingClientRect().bottom > box.bottom) list.scrollTop += by;
      }
      shift();
      const hit = [...grid.children].find((other) => {
        if (other === card || !(other instanceof HTMLElement)) return false;
        const spot = place(other, grid);
        const [x, y] = [at.x - spot.left, at.y - spot.top];
        return x >= 0 && y >= 0 && x < other.offsetWidth && y < other.offsetHeight;
      }) as HTMLElement | undefined;
      if (hit === over) return;
      // Cards of different heights: the one just passed may come to lie under
      // the resting mouse again, which must not send it back and forth.
      const scrolled = list?.scrollTop ?? 0;
      if (Math.hypot(at.x - changedAt.x, at.y + scrolled - changedAt.y) < 4) return;
      over = hit;
      const other = hit?.dataset.card;
      if (!other || !now.includes(id) || !now.includes(other) || !latest.current.mayReplace(id, other)) return;
      changedAt = { x: at.x, y: at.y + scrolled };
      now = moveTo(now, id, other);
      remember(grid);
      draw({ order: now });
    };
    const finish = (keep: boolean) => {
      cancelAnimationFrame(frame);
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", drop);
      window.removeEventListener("pointercancel", stop);
      window.removeEventListener("blur", stop);
      window.removeEventListener("keydown", escape, true);
      cancel.current = null;
      follow.current = null;
      if (!dragging) return;
      remember(grid);
      if (grid.hasPointerCapture(pointer)) grid.releasePointerCapture(pointer);
      delete card.dataset.dragging;
      card.style.translate = "";
      draw({ order: null });
      if (keep && now !== latest.current.ids && now.join("\n") !== latest.current.ids.join("\n")) latest.current.onArrange(now, id);
    };
    const move = (moved: globalThis.PointerEvent) => {
      if (moved.pointerId !== pointer) return;
      at.x = moved.clientX;
      at.y = moved.clientY;
      if (dragging || Math.hypot(at.x - start.x, at.y - start.y) < START_PX) return;
      dragging = true;
      now = latest.current.ids;
      grid.dataset.arranged = "";
      card.dataset.dragging = "";
      grid.setPointerCapture(pointer);
      follow.current = shift;
      drawnAt = performance.now();
      step(drawnAt);
    };
    const drop = (up: globalThis.PointerEvent) => {
      if (up.pointerId === pointer) finish(true);
    };
    const stop = () => finish(false);
    const escape = (key: globalThis.KeyboardEvent) => {
      if (!dragging || key.key !== "Escape") return;
      key.preventDefault();
      key.stopPropagation();
      finish(false);
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", drop);
    window.addEventListener("pointercancel", stop);
    window.addEventListener("blur", stop);
    window.addEventListener("keydown", escape, true);
    cancel.current = stop;
  };

  const onKeyDown = (event: KeyboardEvent<HTMLElement>) => {
    const by = STEPS[event.key];
    const grid = gridRef.current;
    const id = (event.target as Element).closest<HTMLElement>("[data-card]")?.dataset.card;
    if (!by || !event.altKey || event.ctrlKey || event.shiftKey || event.metaKey || !grid || !id) return;
    event.preventDefault();
    const other = ids[ids.indexOf(id) + by];
    if (order || !other || !mayReplace(id, other)) return;
    remember(grid);
    onArrange(moveTo(ids, id, other), id);
  };

  return { order, onPointerDown, onKeyDown };
}
