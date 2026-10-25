// Copyright (c) 2026 AxthrowA. All rights reserved.
import type { DeviceReading } from "./bridge";

function isGenericModel(model: string): boolean {
  const value = model.trim().toLowerCase();
  return (
    value.length < 2 ||
    value === "device" ||
    value === "bluetooth device" ||
    value === "wireless device" ||
    value === "wireless mouse" ||
    value === "wireless keyboard" ||
    value === "bluetooth mouse" ||
    value === "bluetooth keyboard" ||
    value === "hid battery device" ||
    value === "usb gaming mouse" ||
    value.includes("receiver") ||
    value.includes("dongle")
  );
}

/** Brand and model, so a picture and the charge record survive a new USB identity. */
export function deviceIdentity(device: DeviceReading): string {
  const model = (device.model || device.product).trim();
  if (!isGenericModel(model)) return `${device.brandLabel} ${model}`;
  return device.deviceId || model || device.product.trim();
}
