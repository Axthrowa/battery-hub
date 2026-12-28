// Copyright (c) 2026 AxthrowA. All rights reserved.
/** The notes of this build, also the body of its GitHub release (release.yml). */
import text from "../release-notes.md?raw";

export const OWN_NOTES: string = text;
/** The version they name; release.yml refuses to build any other. */
export const NOTES_VERSION = /^# (\S+)/.exec(text)?.[1] ?? "";

/** The bullet lines in the reader's language: Turkish, or English for the
 *  others. Notes without language headings are taken whole. */
export function noteLines(notes: string | null | undefined, locale: string): string[] {
  const heading = locale === "tr" ? "## Türkçe" : "## English";
  const lines = (notes ?? "").split(/\r?\n/).map((line) => line.trim());
  const start = lines.indexOf(heading);
  const rest = lines.slice(start + 1);
  const end = start < 0 ? -1 : rest.findIndex((line) => line.startsWith("## "));
  return (end < 0 ? rest : rest.slice(0, end))
    .filter((line) => line.startsWith("- "))
    .map((line) => line.slice(2))
    .slice(0, 30);
}
