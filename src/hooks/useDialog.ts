// Copyright (c) 2026 AxthrowA. All rights reserved.
import { useEffect, useRef } from "react";

const FOCUSABLE =
  'a[href],button:not([disabled]),input:not([disabled]),select:not([disabled]),textarea:not([disabled]),[tabindex]:not([tabindex="-1"])';

/** Open dialogs, innermost last: only that one answers Tab and Escape. */
const stack: HTMLElement[] = [];

export function focusableIn(root: HTMLElement): HTMLElement[] {
  return [...root.querySelectorAll<HTMLElement>(FOCUSABLE)].filter(
    (element) => !element.closest("[hidden],[inert]") && element.getClientRects().length > 0,
  );
}

/** Where Tab goes from `current` inside a dialog: round from the last to the first and back. */
export function nextFocus(items: readonly HTMLElement[], current: Element | null, backwards: boolean): HTMLElement | null {
  if (items.length === 0) return null;
  const at = current ? items.indexOf(current as HTMLElement) : -1;
  if (at === -1) return backwards ? items[items.length - 1] : items[0];
  if (backwards) return at === 0 ? items[items.length - 1] : null;
  return at === items.length - 1 ? items[0] : null;
}

/**
 * What every dialog here needs from the keyboard: focus moves into it when it
 * opens, Tab stays inside it, Escape closes it, and focus goes back to what
 * opened it. A dialog opened from another (cropping a picture from Settings)
 * takes over until it closes, then hands the keys back.
 *
 * The listener is on the document's bubble phase, so a control inside that
 * handles a key itself (the shortcut recorder, a menu) and stops it or calls
 * `preventDefault` keeps it.
 */
export function useDialog<T extends HTMLElement>(open: boolean, onClose: () => void) {
  const ref = useRef<T>(null);
  const close = useRef(onClose);
  close.current = onClose;
  // Noted while rendering the opening frame: by the time an effect runs, an
  // `autoFocus` inside the dialog has already taken focus from the opener.
  const opener = useRef<HTMLElement | null>(null);
  const wasOpen = useRef(false);
  if (open !== wasOpen.current) {
    wasOpen.current = open;
    if (open) opener.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  }

  useEffect(() => {
    const panel = ref.current;
    if (!open || !panel) return;
    const back = opener.current && !panel.contains(opener.current) ? opener.current : null;
    stack.push(panel);
    if (!panel.contains(document.activeElement)) {
      (focusableIn(panel)[0] ?? panel).focus();
    }

    const onKey = (event: KeyboardEvent) => {
      if (stack[stack.length - 1] !== panel || event.defaultPrevented) return;
      if (event.key === "Escape") {
        event.preventDefault();
        close.current();
      } else if (event.key === "Tab") {
        const target = nextFocus(focusableIn(panel), document.activeElement, event.shiftKey);
        if (target) {
          event.preventDefault();
          target.focus();
        }
      }
    };
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("keydown", onKey);
      const at = stack.lastIndexOf(panel);
      if (at !== -1) stack.splice(at, 1);
      // Only if nothing else has taken focus meanwhile, and the opener is still there.
      if (back?.isConnected && (!document.activeElement || document.activeElement === document.body || panel.contains(document.activeElement))) {
        back.focus();
      }
    };
  }, [open]);

  return ref;
}
