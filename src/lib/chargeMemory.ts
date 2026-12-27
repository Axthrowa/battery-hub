// Copyright (c) 2026 AxthrowA. All rights reserved.
import type { DeviceReading, DeviceSnapshot } from "./bridge";
import { deviceIdentity } from "./identity";

// A connected device still deserves a card when Windows can identify it but
// its battery protocol does not answer. `online` intentionally remains a
// smaller, battery-reading-oriented view used by the tray/backend.
export function visibleDevices(snapshot: DeviceSnapshot | null): DeviceReading[] {
  return snapshot?.devices.filter((device) => device.ok || device.present) ?? [];
}

const CHARGE_FIELDS = [
  "fullChargedAtMs",
  "batteryRuntimeMs",
  "previousBatteryRuntimeMs",
  "consumedPercent",
  "previousConsumedPercent",
  "batteryRuntimeComplete",
  "drainPoints",
  "drainMs",
  "drainByRate",
  "drainByGame",
  "hoursPerFull",
  "healthPercent",
  "healthFadeAtMs",
] as const;

export type ChargeMemory = Pick<DeviceReading, (typeof CHARGE_FIELDS)[number]>;

/** A poll that has not attached history yet must not blank the numbers already shown. */
export function rememberCharge(device: DeviceReading, memory: Map<string, ChargeMemory>): DeviceReading {
  const id = deviceIdentity(device);
  const saved = memory.get(id);
  const charge = Object.fromEntries(
    CHARGE_FIELDS.map((field) => [field, device[field] ?? (saved ?? device)[field]]),
  ) as ChargeMemory;
  if (charge.fullChargedAtMs != null) memory.set(id, charge);
  return saved ? { ...device, ...charge } : device;
}
