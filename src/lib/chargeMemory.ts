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
  | "drainPoints"
  | "drainMs"
  | "drainByRate"
  | "drainByGame"
  | "hoursPerFull"
  | "healthPercent"
  | "healthFadeAtMs"
>;

function kept<T>(next: T | null | undefined, prev: T | null | undefined): T | null | undefined {
  return next != null ? next : prev;
}

/** A poll that has not attached history yet must not blank the numbers already shown. */
export function rememberCharge(device: DeviceReading, memory: Map<string, ChargeMemory>): DeviceReading {
  const id = deviceIdentity(device);
  const saved = memory.get(id);
  const merged: DeviceReading = saved
    ? {
        ...device,
        fullChargedAtMs: kept(device.fullChargedAtMs, saved.fullChargedAtMs),
        batteryRuntimeMs: kept(device.batteryRuntimeMs, saved.batteryRuntimeMs),
        previousBatteryRuntimeMs: kept(device.previousBatteryRuntimeMs, saved.previousBatteryRuntimeMs),
        consumedPercent: kept(device.consumedPercent, saved.consumedPercent),
        previousConsumedPercent: kept(device.previousConsumedPercent, saved.previousConsumedPercent),
        batteryRuntimeComplete: device.batteryRuntimeComplete ?? saved.batteryRuntimeComplete,
        drainPoints: kept(device.drainPoints, saved.drainPoints),
        drainMs: kept(device.drainMs, saved.drainMs),
        drainByRate: device.drainByRate ?? saved.drainByRate,
        drainByGame: device.drainByGame ?? saved.drainByGame,
        hoursPerFull: kept(device.hoursPerFull, saved.hoursPerFull),
        healthPercent: kept(device.healthPercent, saved.healthPercent),
        healthFadeAtMs: kept(device.healthFadeAtMs, saved.healthFadeAtMs),
      }
    : device;
  if (merged.fullChargedAtMs != null) {
    memory.set(id, {
      fullChargedAtMs: merged.fullChargedAtMs,
      batteryRuntimeMs: merged.batteryRuntimeMs,
      previousBatteryRuntimeMs: merged.previousBatteryRuntimeMs,
      consumedPercent: merged.consumedPercent,
      previousConsumedPercent: merged.previousConsumedPercent,
      batteryRuntimeComplete: merged.batteryRuntimeComplete,
      drainPoints: merged.drainPoints,
      drainMs: merged.drainMs,
      drainByRate: merged.drainByRate,
      drainByGame: merged.drainByGame,
      hoursPerFull: merged.hoursPerFull,
      healthPercent: merged.healthPercent,
      healthFadeAtMs: merged.healthFadeAtMs,
    });
  }
  return merged;
}
