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
  /** A firmware version the vendor protocol reported. */
  firmware: boolean;
  /** Moving Windows' audio output to it: headsets only. */
  audio: boolean;
}

export function deviceCapabilities(device: Pick<DeviceReading, "mouseConfig" | "firmware" | "kind" | "historyKey">): Capabilities {
  return {
    mouse: !!device.mouseConfig,
    firmware: !!device.firmware,
    audio: device.kind === "headset" && !!device.historyKey,
  };
}

export function hasDeviceSettings(device: Pick<DeviceReading, "mouseConfig" | "firmware" | "kind" | "historyKey">): boolean {
  const found = deviceCapabilities(device);
  return found.mouse || found.firmware || found.audio;
}
