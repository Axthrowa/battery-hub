// Copyright (c) 2026 AxthrowA. All rights reserved.
import type { DeviceReading, DeviceSnapshot } from "./bridge";

/** Browser-only design fixture. Never used by the packaged Tauri app. */
export function previewDevices(): DeviceSnapshot {
  const now = Date.now();
  const base: DeviceReading = {
    deviceId: "",
    brand: "",
    brandLabel: "",
    manufacturer: "",
    model: "",
    image: null,
    ok: true,
    percent: null,
    charging: false,
    transport: "2.4 GHz",
    product: "",
    error: null,
    present: true,
    taught: false,
    unverified: false,
    rank: 40,
    vendorId: 0,
    productId: 0,
    kind: "device",
    full: false,
    fullChargedAtMs: now - 31 * 60 * 60 * 1000,
    batteryRuntimeMs: 31 * 60 * 60 * 1000 + 40 * 60 * 1000,
    previousBatteryRuntimeMs: 52 * 60 * 60 * 1000,
    consumedPercent: 22,
    previousConsumedPercent: 61,
    batteryActiveMs: 10 * 60 * 60 * 1000,
    batteryRuntimeComplete: false,
    updatedAtMs: now,
  };
  const devices: DeviceReading[] = ([
    {
      ...base,
      deviceId: "preview-mouse",
      brand: "logitech",
      brandLabel: "Logitech",
      manufacturer: "Logitech",
      model: "PRO X SUPERLIGHT 2",
      product: "PRO X SUPERLIGHT 2",
      kind: "mouse",
      percent: 78,
      catalogImage: "/devices/logitech-pro-x2-superstrike.png",
      mouseConfig: {
        target: "logitech:c54d:1",
        dpi: 1600,
        stage: null,
        stages: [],
        dpiRanges: [[100, 200, 1], [202, 500, 2], [505, 1000, 5], [1010, 2000, 10], [2020, 5000, 20], [5050, 10000, 50], [10100, 20000, 100], [20125, 32000, 125], [32200, 44000, 200]],
        pollingHz: 1000,
        pollingChoices: [125, 250, 500, 1000, 2000, 4000, 8000],
        volatile: true,
        verified: true,
        buttons: [0, 1].map(() => ({
          actuation: 3,
          rapidTrigger: 2,
          haptics: 3,
          maxActuation: 10,
          maxRapidTrigger: 5,
          maxHaptics: 5,
        })),
      },
    },
    {
      ...base,
      deviceId: "preview-ajazz",
      brand: "ajazz",
      brandLabel: "Ajazz",
      manufacturer: "Ajazz",
      model: "Ajazz AJ159 Apex",
      product: "Ajazz AJ159 Apex",
      kind: "mouse",
      percent: 92,
      mouseConfig: {
        target: "ajazz:5007",
        dpi: 1600,
        stage: 2,
        stages: [800, 1200, 1600, 1950, 0, 0, 0, 0],
        dpiRanges: [[50, 10000, 50], [10100, 42000, 100]],
        pollingHz: 1000,
        pollingChoices: [125, 250, 500, 1000, 2000, 4000, 8000],
        volatile: false,
        verified: true,
        buttons: [],
      },
    },
    {
      ...base,
      deviceId: "preview-keyboard",
      brand: "aula",
      brandLabel: "Aula",
      manufacturer: "Aula",
      model: "F75",
      product: "Aula F75",
      kind: "keyboard",
      percent: 16,
      consumedPercent: 84,
      batteryRuntimeMs: 46 * 60 * 60 * 1000,
      previousBatteryRuntimeMs: null,
      previousConsumedPercent: null,
      catalogImage: "/devices/aula-f75.png",
    },
    {
      ...base,
      deviceId: "preview-headset",
      brand: "razer",
      brandLabel: "Razer",
      manufacturer: "Razer",
      model: "BlackShark V2 HyperSpeed",
      product: "BlackShark V2 HyperSpeed",
      kind: "headset",
      percent: 100,
      full: true,
      charging: true,
      fullChargedAtMs: now - 25 * 60 * 1000,
      batteryRuntimeMs: 0,
      consumedPercent: 0,
      catalogImage: "/devices/razer-blackshark-v2-hyperspeed.png",
    },
    {
      ...base,
      deviceId: "preview-speaker",
      brand: "soundcore",
      brandLabel: "Soundcore",
      manufacturer: "Soundcore",
      model: "Select 4 Go",
      product: "soundcore Select 4 Go",
      kind: "speaker",
      percent: 84,
      percentRange: [80, 100],
      transport: "Bluetooth",
      catalogImage: "/devices/soundcore-select-4-go.png",
    },
  ] satisfies DeviceReading[]).map((device) => ({
    ...device,
    historyKey: `preview:${device.deviceId}`,
    lowThreshold: ({ mouse: 20, keyboard: 15, headset: 10, speaker: 10, gamepad: 15, device: 20 } as const)[device.kind],
    ...(device.kind === "mouse" && device.deviceId === "preview-mouse"
      ? { hoursPerFull: 61.5, healthPercent: 91, firmware: "MPM 42.00.B0011" }
      : {}),
  }));
  return {
    devices,
    online: devices,
    updatedAtMs: now,
    primary: {
      ok: true,
      percent: 78,
      charging: false,
      transport: "2.4 GHz",
      product: "PRO X SUPERLIGHT 2",
      error: null,
      updatedAtMs: now,
    },
  };
}

/**
 * A believable fortnight for a preview card: a weekday drain, an evening
 * charge every few days, and a night the app was not running. Browser-only.
 */
export function previewHistory(key: string, days: number): [number, number, number][] {
  const seed = [...key].reduce((sum, c) => sum + c.charCodeAt(0), 0);
  const now = Math.floor(Date.now() / 1000);
  const start = now - days * 86_400;
  const out: [number, number, number][] = [];
  let level = 60 + (seed % 35);
  for (let t = start; t <= now; t += 900) {
    const hour = new Date(t * 1000).getHours();
    const day = Math.floor((t - start) / 86_400);
    if (day === 3 && hour < 9) continue;
    const charging = hour >= 19 && hour < 21 && day % 3 === seed % 3 && level < 95;
    if (charging) level = Math.min(100, level + 6);
    else if (hour >= 9 && hour < 23) level = Math.max(3, level - ((seed + hour) % 3 === 0 ? 1 : 0));
    out.push([t, level, charging ? 1 : 0]);
  }
  return out;
}
