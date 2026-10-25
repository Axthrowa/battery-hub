// Copyright (c) 2026 AxthrowA. All rights reserved.
import { describe, expect, it } from "vitest";
import type { DeviceReading } from "./bridge";
import { deviceIdentity } from "./identity";
import { previewDevices } from "./previewDevices";

function device(over: Partial<DeviceReading>): DeviceReading {
  return { ...previewDevices().devices[0], ...over };
}

describe("deviceIdentity", () => {
  it("keeps a generic windows name on the device id", () => {
    expect(deviceIdentity(device({ brandLabel: "Logitech", model: "Wireless Mouse", product: "Wireless Mouse", deviceId: "endpoint-a" }))).toBe(
      "endpoint-a",
    );
  });

  it("keeps a real model name across a new usb identity", () => {
    expect(deviceIdentity(device({ brandLabel: "Razer", model: "Viper V3", product: "Viper V3", deviceId: "endpoint-a" }))).toBe("Razer Viper V3");
  });
});
