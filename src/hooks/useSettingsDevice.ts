// Copyright (c) 2026 AxthrowA. All rights reserved.
import { useRef } from "react";
import type { DeviceReading, DeviceSnapshot } from "../lib/bridge";
import { visibleDevices } from "../lib/chargeMemory";
import { deviceIdentity } from "../lib/identity";

/**
 * The device whose settings window is open. One that falls asleep keeps its
 * window, as it was last read: otherwise the window would close over a
 * half-made change and open again by itself when the device wakes up.
 */
export function useSettingsDevice(devices: DeviceSnapshot | null, id: string | null): DeviceReading | null {
  const last = useRef<DeviceReading | null>(null);
  const live = id ? visibleDevices(devices).find((device) => device.ok && deviceIdentity(device) === id) : undefined;
  if (live) last.current = live;
  else if (last.current && deviceIdentity(last.current) !== id) last.current = null;
  return last.current;
}
