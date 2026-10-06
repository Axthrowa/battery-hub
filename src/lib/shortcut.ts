// Copyright (c) 2026 AxthrowA. All rights reserved.

export const DEFAULT_SHORTCUT = "Ctrl+Alt+B";

const MODIFIER_CODES = new Set([
  "ControlLeft",
  "ControlRight",
  "AltLeft",
  "AltRight",
  "ShiftLeft",
  "ShiftRight",
  "MetaLeft",
  "MetaRight",
  "OSLeft",
  "OSRight",
]);

type KeyChord = Pick<KeyboardEvent, "ctrlKey" | "altKey" | "shiftKey" | "metaKey" | "code">;

/**
 * The shortcut a key press names, in the form the tray registers ("Ctrl+Alt+B"),
 * or `null` while only modifiers are down or when no modifier is: a bare key
 * would fire on every press of it, in every app. The key is the physical one
 * (`code`), so the shortcut does not move with the keyboard layout.
 */
export function acceleratorFrom(event: KeyChord): string | null {
  if (!event.code || MODIFIER_CODES.has(event.code)) return null;
  const modifiers = [
    event.ctrlKey ? "Ctrl" : null,
    event.altKey ? "Alt" : null,
    event.shiftKey ? "Shift" : null,
    event.metaKey ? "Super" : null,
  ].filter((part): part is string => !!part);
  if (!modifiers.length) return null;
  const key = event.code.startsWith("Key")
    ? event.code.slice(3)
    : event.code.startsWith("Digit")
      ? event.code.slice(5)
      : event.code;
  return [...modifiers, key].join("+");
}
