// Copyright (c) 2026 AxthrowA. All rights reserved.
import type { DeviceReading, DeviceSnapshot } from "./bridge";
import { deviceIdentity } from "./identity";

// A connected device still deserves a card when Windows can identify it but
// its battery protocol does not answer. `online` intentionally remains a
// smaller, battery-reading-oriented view used by the tray/backend.
export function visibleDevices(snapshot: DeviceSnapshot | null): DeviceReading[] {
  return snapshot?.devices.filter((device) => device.ok || device.present) ?? [];
}

export type ChargeMemory = Pick<
  DeviceReading,
  | "fullChargedAtMs"
  | "batteryRuntimeMs"
  | "previousBatteryRuntimeMs"
  | "consumedPercent"
  | "previousConsumedPercent"
  | "batteryRuntimeComplete"
>;

/** A poll that has not attached history yet must not blank the numbers already shown. */
export function rememberCharge(device: DeviceReading, memory: Map<string, ChargeMemory>): DeviceReading {
  const id = deviceIdentity(device);
  if (device.fullChargedAtMs != null) {
    memory.set(id, {
      fullChargedAtMs: device.fullChargedAtMs,
      batteryRuntimeMs: device.batteryRuntimeMs,
      previousBatteryRuntimeMs: device.previousBatteryRuntimeMs,
      consumedPercent: device.consumedPercent,
      previousConsumedPercent: device.previousConsumedPercent,
      batteryRuntimeComplete: device.batteryRuntimeComplete,
    });
    return device;
  }
  const saved = memory.get(id);
  return saved ? { ...device, ...saved } : device;
}
