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
    updatedAtMs: now,
  };
  const devices: DeviceReading[] = [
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
      charging: true,
      catalogImage: "/devices/logitech-pro-x2-superstrike.svg",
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
      catalogImage: "/devices/aula-f75.svg",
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
      catalogImage: "/devices/razer-blackshark-v2-hyperspeed.svg",
    },
  ];
  return {
    devices,
    online: devices,
    updatedAtMs: now,
    primary: {
      ok: true,
      percent: 78,
      charging: true,
      transport: "2.4 GHz",
      product: "PRO X SUPERLIGHT 2",
      error: null,
      updatedAtMs: now,
    },
  };
}
