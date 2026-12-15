// Copyright (c) 2026 AxthrowA. All rights reserved.
import type { DeviceReading } from "./bridge";

/**
 * What the device settings window can show for a device: only what the
 * device itself answered. A section with nothing behind it is not drawn, and
 * a device with no section has no settings entry at all.
 */
export interface Capabilities {
  /** DPI, report rate and the like, read back from the mouse. */
  mouse: boolean;
  /** A firmware version the vendor protocol reported, or a brand whose own
   *  app updates firmware (src-tauri/src/firmware.rs). */
  firmware: boolean;
  /** Moving Windows' audio output to it: headsets only. */
  audio: boolean;
}

/** Brands whose own app Battery Hub can hand a firmware update to. */
export const FIRMWARE_APP_BRANDS = ["logitech", "razer", "steelseries", "corsair"];

type Fields = Pick<DeviceReading, "mouseConfig" | "firmware" | "kind" | "historyKey"> & { brandLabel?: string };

export function deviceCapabilities(device: Fields): Capabilities {
  const brand = (device.brandLabel ?? "").toLowerCase();
  return {
    mouse: !!device.mouseConfig,
    firmware: !!device.firmware || FIRMWARE_APP_BRANDS.some((name) => brand.includes(name)),
    audio: device.kind === "headset" && !!device.historyKey,
  };
}

export function hasDeviceSettings(device: Fields): boolean {
  const found = deviceCapabilities(device);
  return found.mouse || found.firmware || found.audio;
}
