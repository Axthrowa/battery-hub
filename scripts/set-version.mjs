// Copyright (c) 2026 AxthrowA. All rights reserved.
// Set the app version everywhere it is written, in one step:
//   npm run version:set -- 0.3.44
// package.json, package-lock.json (twice), src-tauri/tauri.conf.json,
// src-tauri/Cargo.toml and the battery-hub entry in src-tauri/Cargo.lock.
// Line endings are kept as they are (the tree is CRLF).
import { readFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { dirname, join } from "node:path";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const next = process.argv[2];
if (!/^\d+\.\d+\.\d+$/.test(next ?? "")) {
  console.error("usage: npm run version:set -- <major.minor.patch>");
  process.exit(1);
}
const current = JSON.parse(readFileSync(join(root, "package.json"), "utf8")).version;

/** Replace exactly `count` occurrences, or stop without writing anything. */
const edits = [
  ["package.json", `"version": "${current}"`, `"version": "${next}"`, 1],
  ["package-lock.json", `"version": "${current}"`, `"version": "${next}"`, 2],
  ["src-tauri/tauri.conf.json", `"version": "${current}"`, `"version": "${next}"`, 1],
  ["src-tauri/Cargo.toml", `version = "${current}"`, `version = "${next}"`, 1],
  ["src-tauri/Cargo.lock", /(name = "battery-hub"\r?\nversion = ")[^"]+(")/, `$1${next}$2`, 1],
];

const results = edits.map(([file, from, to, count]) => {
  const path = join(root, file);
  const text = readFileSync(path, "utf8");
  let seen = 0;
  const pattern = typeof from === "string" ? new RegExp(from.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"), "g") : new RegExp(from, "g");
  const updated = text.replace(pattern, (...match) => {
    seen += 1;
    if (seen > count) return match[0];
    return typeof from === "string" ? to : to.replace("$1", match[1]).replace("$2", match[2]);
  });
  if (seen < count) {
    console.error(`${file}: expected ${count} match(es) for ${current}, found ${seen}; nothing was written`);
    process.exit(1);
  }
  return [path, updated];
});
for (const [path, updated] of results) writeFileSync(path, updated);
console.log(`${current} -> ${next}`);
