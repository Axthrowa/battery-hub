// Copyright (c) 2026 AxthrowA. All rights reserved.
import { invoke } from "@tauri-apps/api/core";
import { isTauri } from "./bridge";
import { version as APP_VERSION } from "../../package.json";

const inFlight = new Set<string>();
const missed = new Set<string>();

/** Brand and model, stable across polls so a miss is not searched again this session. */
export function imageAttemptId(brand: string, model: string): string {
  return `${brand.trim().toLowerCase()}|${model.trim().toLowerCase()}`;
}

export function imageMissed(id: string): boolean {
  return missed.has(id);
}

export function rememberImageMiss(id: string) {
  missed.add(id);
}

export function imageLookupBusy(id: string): boolean {
  return inFlight.has(id);
}

export function markImageLookup(id: string) {
  inFlight.add(id);
}

export function clearImageLookup(id: string) {
  inFlight.delete(id);
}

/**
 * A data URI when a picture was found, null when the search finished empty,
 * and undefined when the request itself failed and can be tried again later.
 */
export async function lookupDeviceImage(
  brand: string,
  model: string,
): Promise<string | null | undefined> {
  if (!isTauri) return null;
  try {
    return await invoke<string | null>("lookup_device_image", { brand, model });
  } catch (err) {
    console.error("lookup_device_image failed", err);
    return undefined;
  }
}

export async function lookupBrandLogo(brand: string): Promise<string | null | undefined> {
  if (!isTauri) return null;
  try {
    return await invoke<string | null>("lookup_brand_logo", { brand });
  } catch (err) {
    console.error("lookup_brand_logo failed", err);
    return undefined;
  }
}

/** One colour a model comes in, with its picture (a PNG data URI). */
export interface DeviceColour {
  name: string;
  image: string;
}

/** The colours the bundled product database knows for this model; not `complete` when a picture did not arrive. */
export async function lookupDeviceColours(brand: string, model: string): Promise<{ colours: DeviceColour[]; complete: boolean }> {
  if (!isTauri) return { colours: import.meta.env.DEV ? await previewColours(model) : [], complete: true };
  try {
    return await invoke("device_colours", { brand, model });
  } catch (err) {
    console.error("device_colours failed", err);
    return { colours: [], complete: false };
  }
}

/** Dev preview only: the bundled colours of the product whose name holds every word of the model. */
async function previewColours(model: string): Promise<DeviceColour[]> {
  const words = model.toLowerCase().split(/[^a-z0-9]+/).filter(Boolean);
  const index: { name: string; colors?: { name: string; file?: string; image?: string }[] }[] = await (await fetch("/product-images.json")).json();
  const entry = index
    .filter((e) => e.colors && words.every((w) => e.name.toLowerCase().split(/[^a-z0-9]+/).includes(w)))
    .sort((a, b) => a.name.length - b.name.length)[0];
  return entry?.colors?.map((c) => ({ name: c.name, image: c.file ?? c.image ?? "" })).filter((c) => c.image) ?? [];
}

/**
 * Card pictures the app chose itself (and the colour, when one was picked
 * from the model's colours), with the app version that chose them. A newer
 * version's product database may have a better picture: those are replaced,
 * while a picture the user imported is never touched.
 */
const AUTO_KEY = "battery-hub.auto-card-images";

interface AutoImage {
  version: string;
  colour?: string;
}

function readAuto(): Record<string, AutoImage> {
  try {
    return JSON.parse(localStorage.getItem(AUTO_KEY) ?? "{}") as Record<string, AutoImage>;
  } catch {
    return {};
  }
}

function writeAuto(map: Record<string, AutoImage>) {
  try {
    localStorage.setItem(AUTO_KEY, JSON.stringify(map));
  } catch {
    // Without storage the picture simply stays until the user changes it.
  }
}

/** How the card's picture was chosen: undefined for the user's own import. */
export function autoImage(key: string): AutoImage | undefined {
  return readAuto()[key];
}

/** Whether an automatic picture came from an older version's database. */
export function autoImageStale(key: string): boolean {
  const auto = readAuto()[key];
  return !!auto && auto.version !== APP_VERSION;
}

export function markAutoImage(key: string, colour?: string) {
  writeAuto({ ...readAuto(), [key]: { version: APP_VERSION, ...(colour ? { colour } : {}) } });
}

export function forgetAutoImage(key: string) {
  const map = readAuto();
  if (!(key in map)) return;
  delete map[key];
  writeAuto(map);
}

const ADOPTED_KEY = "battery-hub.auto-card-images-adopted";

/**
 * Card pictures saved before the app recorded which ones it chose itself.
 * Its own were at most 256 px (the product database's size); a picture the
 * user imported is cropped to the card and larger. Each card is looked at
 * once: a small one is adopted as the app's, so a newer database replaces it.
 */
export async function adoptLegacyAutoImage(key: string, uri: string): Promise<void> {
  let adopted: string[] = [];
  try {
    adopted = JSON.parse(localStorage.getItem(ADOPTED_KEY) ?? "[]") as string[];
  } catch {
    return;
  }
  if (adopted.includes(key) || readAuto()[key]) return;
  const size = await new Promise<number>((resolve) => {
    const image = new Image();
    image.onload = () => resolve(Math.max(image.naturalWidth, image.naturalHeight));
    image.onerror = () => resolve(Number.POSITIVE_INFINITY);
    image.src = uri;
  });
  if (size <= 256) writeAuto({ ...readAuto(), [key]: { version: "legacy" } });
  try {
    localStorage.setItem(ADOPTED_KEY, JSON.stringify([...adopted, key]));
  } catch {
    // Looked at again next time; harmless.
  }
}
