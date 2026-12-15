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
  /** A firmware version the vendor protocol reported, or the brand's own
   *  app is installed to update it (src-tauri/src/firmware.rs). */
  firmware: boolean;
  /** Moving Windows' audio output to it: headsets only. */
  audio: boolean;
}

type Fields = Pick<DeviceReading, "mouseConfig" | "firmware" | "kind" | "historyKey" | "vendorApp">;

export function deviceCapabilities(device: Fields): Capabilities {
  return {
    mouse: !!device.mouseConfig,
    firmware: !!device.firmware || !!device.vendorApp,
    audio: device.kind === "headset" && !!device.historyKey,
  };
}

export function hasDeviceSettings(device: Fields): boolean {
  const found = deviceCapabilities(device);
  return found.mouse || found.firmware || found.audio;
}
