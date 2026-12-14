// Copyright (c) 2026 AxthrowA. All rights reserved.
import type { DeviceReading } from "./bridge";

/** All the chosen devices, or only the one with the least battery left. */
export type HudMode = "all" | "lowest";

/**
 * The rows the mini HUD draws: the dashboard's order, less the devices left
 * out of the HUD, and with `lowest` only the one closest to running out.
 */
export function hudDevices<T extends Pick<DeviceReading, "percent">>(
  shown: T[],
  identity: (device: T) => string,
  left: readonly string[],
  mode: HudMode,
): T[] {
  const picked = shown.filter((device) => !left.includes(identity(device)));
  if (mode === "all") return picked;
  const measured = picked.filter((device) => device.percent != null);
  if (measured.length === 0) return picked.slice(0, 1);
  return [measured.reduce((low, device) => ((device.percent ?? 101) < (low.percent ?? 101) ? device : low))];
}
