// Copyright (c) 2026 AxthrowA. All rights reserved.
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import type { CSSProperties } from "react";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow, LogicalSize } from "@tauri-apps/api/window";
import { EVENT_DEVICES, isTauri, lastDevices, levelNumber, onEvent } from "../lib/bridge";
import type { DeviceReading, DeviceSnapshot } from "../lib/bridge";
import { deviceIdentity } from "../lib/identity";
import { arrangeCards } from "../lib/deviceOrder";
import { useSettings } from "../context/SettingsContext";
import { levelColor } from "./BatteryRing";
import appIcon from "../../src-tauri/icons/128x128.png";
import { brandAccent } from "./BrandLogo";
import { DeviceArtwork } from "./DeviceArtwork";
import { useCardImages } from "../lib/images";

const WIDTH = 210;

function shownDevices(snapshot: DeviceSnapshot | null): DeviceReading[] {
  return snapshot?.devices.filter((device) => device.ok) ?? [];
}

/** The mini HUD window: one compact line per device, its picture in place of its name, draggable anywhere. */
export function Hud() {
  const { settings } = useSettings();
  const [devices, setDevices] = useState<DeviceReading[]>([]);
  const [opacity, setOpacity] = useState(85);
  // Read from the dashboard's localStorage mirror: the HUD has no store permission.
  const { cardImageFor } = useCardImages();
  const box = useRef<HTMLDivElement>(null);
  const shown = arrangeCards(devices, deviceIdentity, settings.pinnedDevices, settings.hiddenDevices).shown;

  useEffect(() => {
    if (import.meta.env.DEV && !isTauri && new URLSearchParams(window.location.search).has("preview")) {
      void import("../lib/previewDevices").then((mod) => setDevices(shownDevices(mod.previewDevices())));
    }
    void lastDevices().then((snapshot) => setDevices(shownDevices(snapshot)));
    const offDevices = onEvent<DeviceSnapshot>(EVENT_DEVICES, (snapshot) => setDevices(shownDevices(snapshot)));
    const offConfig = onEvent<{ opacity: number }>("hud://config", (config) => setOpacity(config.opacity));
    if (isTauri) void invoke<{ opacity: number }>("hud_config").then((config) => setOpacity(config.opacity));
    return () => {
      void offDevices.then((stop) => stop());
      void offConfig.then((stop) => stop());
    };
  }, []);

  // The window fits its list, so nothing is cut off and nothing is empty.
  useLayoutEffect(() => {
    if (!isTauri || !box.current) return;
    const height = Math.ceil(box.current.getBoundingClientRect().height);
    void getCurrentWindow().setSize(new LogicalSize(WIDTH, Math.max(40, height)));
  }, [shown.length]);

  return (
    <div ref={box} className="hud" data-tauri-drag-region style={{ "--hud-opacity": opacity / 100 } as CSSProperties}>
      {shown.length === 0 ? (
        <p className="hud-empty" data-tauri-drag-region>
          —
        </p>
      ) : (
        shown.map((device) => {
          const name = device.model.trim() || device.product.trim() || device.brandLabel;
          const color = levelColor(device.percent, device.ok);
          return (
            <div
              key={device.deviceId || name}
              className="hud-row"
              data-tauri-drag-region
              style={{ "--level-color": color } as CSSProperties}
              title={name}
            >
              <span className="hud-picture" data-tauri-drag-region>
                <DeviceArtwork
                  kind={device.kind}
                  image={device.image}
                  catalogImage={device.catalogImage}
                  photo={cardImageFor(deviceIdentity(device))}
                  accent={brandAccent(device.brand)}
                  title={name}
                />
              </span>
              {/* The app's own battery, coloured up to the level and grey above it. */}
              <span
                className="hud-battery"
                data-tauri-drag-region
                data-tone={device.percent == null ? "none" : device.percent >= 50 ? "good" : device.percent >= 20 ? "fair" : "poor"}
                style={{ "--level": `${Math.min(100, Math.max(0, device.percent ?? 0))}` } as CSSProperties}
                aria-hidden
              >
                <img src={appIcon} alt="" draggable={false} />
                <img src={appIcon} alt="" draggable={false} />
              </span>
              <span className="hud-level" data-tauri-drag-region>
                {device.charging && !device.full ? "⚡" : ""}
                {device.percent != null ? `${levelNumber(device)}%` : "—"}
              </span>
            </div>
          );
        })
      )}
    </div>
  );
}
