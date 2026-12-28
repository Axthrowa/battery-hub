// Copyright (c) 2026 AxthrowA. All rights reserved.
import { expect, test } from "vitest";
import { NOTES_VERSION, OWN_NOTES, noteLines } from "./releaseNotes";

test("the notes come in the reader's language", () => {
  const notes = "Setup installs.\r\n\r\n## English\r\n- One\r\n- Two\r\n\r\n## Türkçe\r\n- Bir\r\n";
  expect(noteLines(notes, "tr")).toEqual(["Bir"]);
  expect(noteLines(notes, "de")).toEqual(["One", "Two"]);
  expect(noteLines("Changes:\n- Old style", "tr")).toEqual(["Old style"]);
  expect(noteLines(null, "en")).toEqual([]);
});

test("this version has the same notes in both languages, one line each", () => {
  const english = noteLines(OWN_NOTES, "en");
  expect(english.length).toBeGreaterThan(0);
  expect(noteLines(OWN_NOTES, "tr")).toHaveLength(english.length);
  expect(NOTES_VERSION).toMatch(/^\d+\.\d+\.\d+$/);
  for (const line of OWN_NOTES.split(/\r?\n/)) expect(line).toMatch(/^($|# |## |- )/);
});
