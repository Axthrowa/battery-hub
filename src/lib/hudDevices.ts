// Copyright (c) 2026 AxthrowA. All rights reserved.
import type { DeviceReading } from "./bridge";

/** All the chosen devices, only the one with the least battery left, or one at a time in turn. */
export type HudMode = "all" | "lowest" | "cycle";

/** How long `cycle` shows each device. */
export const HUD_CYCLE_MS = 5000;

/**
 * The rows the mini HUD draws: the dashboard's order, less the devices left
 * out of the HUD, and with `lowest` only the one closest to running out.
 * With `cycle` only the device whose turn it is.
 */
export function hudDevices<T extends Pick<DeviceReading, "percent">>(
  shown: T[],
  identity: (device: T) => string,
  left: readonly string[],
  mode: HudMode,
  turn = 0,
): T[] {
  const picked = shown.filter((device) => !left.includes(identity(device)));
  if (mode === "all") return picked;
  if (mode === "cycle") {
    const at = picked.length > 0 ? turn % picked.length : 0;
    return picked.slice(at, at + 1);
  }
  const measured = picked.filter((device) => device.percent != null);
  if (measured.length === 0) return picked.slice(0, 1);
  return [measured.reduce((low, device) => ((device.percent ?? 101) < (low.percent ?? 101) ? device : low))];
}
