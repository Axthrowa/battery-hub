// Copyright (c) 2026 AxthrowA. All rights reserved.
import type { Locale } from "./resources";

/**
 * The languages offered, each under its own name: someone looking for their
 * language finds it by the word they would use for it, whatever the panel is
 * showing at the time. These names are not translated on purpose.
 */
export const LOCALES: { id: Locale; name: string; short: string; intl: string }[] = [
  { id: "tr", name: "Türkçe", short: "TR", intl: "tr-TR" },
  { id: "en", name: "English", short: "EN", intl: "en-GB" },
  { id: "de", name: "Deutsch", short: "DE", intl: "de-DE" },
  { id: "es", name: "Español", short: "ES", intl: "es-ES" },
  { id: "ru", name: "Русский", short: "RU", intl: "ru-RU" },
];

export function isLocale(value: unknown): value is Locale {
  return LOCALES.some((item) => item.id === value);
}

/**
 * The tag dates and times are formatted with. English keeps the form each
 * place used before (`en-US` for the card's clock, `en-GB` elsewhere).
 */
export function intlLocale(locale: string, english = "en-GB"): string {
  if (locale === "en") return english;
  return LOCALES.find((item) => item.id === locale)?.intl ?? english;
}
