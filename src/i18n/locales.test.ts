// Copyright (c) 2026 AxthrowA. All rights reserved.
import { describe, expect, it } from "vitest";
import { intlLocale, isLocale, LOCALES } from "./locales";
import de from "./lang/de";
import en from "./lang/en";
import es from "./lang/es";
import ru from "./lang/ru";
import tr from "./lang/tr";

const resources = { tr, en, de, es, ru } as Record<string, Record<string, string>>;

/** Every `{{name}}` a string expects. */
function placeholders(text: string): string[] {
  return [...text.matchAll(/\{\{\s*(\w+)\s*\}\}/g)].map((match) => match[1]).sort();
}

describe("translations", () => {
  const reference = resources.tr;

  it("offers every language the resources hold, and no other", () => {
    expect(LOCALES.map((item) => item.id).sort()).toEqual(Object.keys(resources).sort());
  });

  for (const { id } of LOCALES) {
    const strings = resources[id];

    it(`${id} has exactly the Turkish keys`, () => {
      expect(Object.keys(strings).sort()).toEqual(Object.keys(reference).sort());
    });

    it(`${id} keeps every placeholder and leaves no string empty`, () => {
      for (const [key, text] of Object.entries(reference)) {
        expect(placeholders(strings[key] ?? ""), `${id}.${key}`).toEqual(placeholders(text));
        expect((strings[key] ?? "").trim(), `${id}.${key}`).not.toBe("");
      }
    });
  }
});

describe("locales", () => {
  it("knows its own languages only", () => {
    expect(isLocale("de")).toBe(true);
    expect(isLocale("fr")).toBe(false);
    expect(isLocale(undefined)).toBe(false);
  });

  it("formats dates in each language, English as each place did before", () => {
    expect(intlLocale("tr")).toBe("tr-TR");
    expect(intlLocale("ru")).toBe("ru-RU");
    expect(intlLocale("en")).toBe("en-GB");
    expect(intlLocale("en", "en-US")).toBe("en-US");
    expect(intlLocale("xx")).toBe("en-GB");
  });
});
