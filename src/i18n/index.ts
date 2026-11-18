// Copyright (c) 2026 AxthrowA. All rights reserved.
import i18n from "i18next";
import { initReactI18next } from "react-i18next";
import type { Locale } from "./resources";

// One chunk per language; only the one in use is fetched. No fallback language
// is needed: locales.test.ts keeps every language on exactly the same keys.
const bundles: Record<Locale, () => Promise<{ default: Record<string, string> }>> = {
  tr: () => import("./lang/tr"),
  en: () => import("./lang/en"),
  de: () => import("./lang/de"),
  es: () => import("./lang/es"),
  ru: () => import("./lang/ru"),
};

void i18n.use(initReactI18next).init({
  resources: {},
  lng: "tr",
  fallbackLng: false,
  interpolation: { escapeValue: false },
  react: { useSuspense: false },
});

/** Fetch the language if it is not loaded yet, then switch to it. */
export async function loadLanguage(locale: Locale): Promise<void> {
  if (!i18n.hasResourceBundle(locale, "translation")) {
    i18n.addResourceBundle(locale, "translation", (await bundles[locale]()).default);
  }
  await i18n.changeLanguage(locale);
}

export default i18n;
