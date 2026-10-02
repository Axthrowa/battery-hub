// Copyright (c) 2026 AxthrowA. All rights reserved.
import { invoke } from "@tauri-apps/api/core";
import { isTauri } from "./bridge";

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

/** The colours the bundled product database knows for this model. */
export async function lookupDeviceColours(brand: string, model: string): Promise<DeviceColour[]> {
  if (!isTauri) return import.meta.env.DEV ? previewColours(model) : [];
  try {
    return await invoke<DeviceColour[]>("device_colours", { brand, model });
  } catch (err) {
    console.error("device_colours failed", err);
    return [];
  }
}

/** Dev preview only: the bundled colours of the product whose name holds every word of the model. */
async function previewColours(model: string): Promise<DeviceColour[]> {
  const words = model.toLowerCase().split(/[^a-z0-9]+/).filter(Boolean);
  const index: { name: string; colors?: { name: string; file: string }[] }[] = await (await fetch("/product-images.json")).json();
  const entry = index
    .filter((e) => e.colors && words.every((w) => e.name.toLowerCase().split(/[^a-z0-9]+/).includes(w)))
    .sort((a, b) => a.name.length - b.name.length)[0];
  return entry?.colors?.map((c) => ({ name: c.name, image: c.file })) ?? [];
}
