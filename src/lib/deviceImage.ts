import { invoke } from "@tauri-apps/api/core";
import { isTauri } from "./bridge";

const ATTEMPTS_KEY = "image-lookups";
const inFlight = new Set<string>();

/** Brand and model, stable across polls so a miss is not searched again. */
export function imageAttemptId(brand: string, model: string): string {
  return `${brand.trim().toLowerCase()}|${model.trim().toLowerCase()}`;
}

export function readImageAttempts(): Set<string> {
  try {
    const raw = localStorage.getItem(ATTEMPTS_KEY);
    const list = raw ? (JSON.parse(raw) as string[]) : [];
    return new Set(list.filter((item) => typeof item === "string"));
  } catch {
    return new Set();
  }
}

export function rememberImageAttempt(id: string) {
  const attempts = readImageAttempts();
  attempts.add(id);
  try {
    localStorage.setItem(ATTEMPTS_KEY, JSON.stringify([...attempts]));
  } catch {
    /* storage unavailable */
  }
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
