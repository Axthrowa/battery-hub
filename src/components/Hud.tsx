// Copyright (c) 2026 AxthrowA. All rights reserved.
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import type { CSSProperties } from "react";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow, LogicalSize } from "@tauri-apps/api/window";
import { EVENT_DEVICES, isTauri, lastDevices, levelNumber, onEvent, openDeviceSettings } from "../lib/bridge";
import { hasDeviceSettings } from "../lib/capabilities";
import type { DeviceReading, DeviceSnapshot, HudConfig } from "../lib/bridge";
import { deviceIdentity } from "../lib/identity";
import { arrangeCards } from "../lib/deviceOrder";
import { HUD_CYCLE_MS, hudDevices } from "../lib/hudDevices";
import { useSettings } from "../context/SettingsContext";
import { levelColor } from "./BatteryRing";
import appIcon from "../../src-tauri/icons/128x128.png";
import { brandAccent } from "./BrandLogo";
import { DeviceArtwork } from "./DeviceArtwork";
import { useCardImages } from "../lib/images";

function shownDevices(snapshot: DeviceSnapshot | null): DeviceReading[] {
  return snapshot?.devices.filter((device) => device.ok) ?? [];
}

/** The mini HUD window: one compact line per device, its picture in place of its name, draggable anywhere. */
export function Hud() {
  const { settings } = useSettings();
  const [devices, setDevices] = useState<DeviceReading[]>([]);
  const [opacity, setOpacity] = useState(85);
  const [color, setColor] = useState(0x080d14);
  // Read from the dashboard's localStorage mirror: the HUD has no store permission.
  const { cardImageFor } = useCardImages();
  const box = useRef<HTMLDivElement>(null);
  const [turn, setTurn] = useState(0);
  useEffect(() => {
    if (settings.hudMode !== "cycle") return;
    const timer = window.setInterval(() => setTurn((value) => value + 1), HUD_CYCLE_MS);
    return () => window.clearInterval(timer);
  }, [settings.hudMode]);
  const shown = hudDevices(
    arrangeCards(devices, deviceIdentity, settings.pinnedDevices, settings.hiddenDevices).shown,
    deviceIdentity,
    settings.hudHidden,
    settings.hudMode,
    turn,
  );

  useEffect(() => {
    if (import.meta.env.DEV && !isTauri && new URLSearchParams(window.location.search).has("preview")) {
      void import("../lib/previewDevices").then((mod) => setDevices(shownDevices(mod.previewDevices())));
    }
    void lastDevices().then((snapshot) => setDevices(shownDevices(snapshot)));
    const offDevices = onEvent<DeviceSnapshot>(EVENT_DEVICES, (snapshot) => setDevices(shownDevices(snapshot)));
    const apply = (config: HudConfig) => {
      setOpacity(config.opacity);
      setColor(config.color);
    };
    const offConfig = onEvent<HudConfig>("hud://config", apply);
    if (isTauri) void invoke<HudConfig>("hud_config").then(apply);
    return () => {
      void offDevices.then((stop) => stop());
      void offConfig.then((stop) => stop());
    };
  }, []);

  // The window fits its list both ways, so nothing is cut off and there is
  // no empty strip beside the levels. Resized only when the size changed.
  // Watched rather than measured per render: the charging bolt's emoji font
  // loads late and widens the row after React is done with it.
  const size = useRef("");
  useLayoutEffect(() => {
    const node = box.current;
    if (!isTauri || !node) return;
    const fit = () => {
      const rect = node.getBoundingClientRect();
      const width = Math.ceil(rect.width);
      const height = Math.max(40, Math.ceil(rect.height));
      if (size.current === `${width}x${height}`) return;
      size.current = `${width}x${height}`;
      void getCurrentWindow().setSize(new LogicalSize(width, height));
    };
    fit();
    const observer = new ResizeObserver(fit);
    observer.observe(node);
    return () => observer.disconnect();
  }, []);

  const [red, green, blue] = [(color >> 16) & 255, (color >> 8) & 255, color & 255];
  const background = `${red}, ${green}, ${blue}`;
  // A light background gets dark text.
  const light = 0.299 * red + 0.587 * green + 0.114 * blue > 150;

  return (
    <div
      ref={box}
      className="hud"
      data-light={light || undefined}
      data-tauri-drag-region
      style={{ "--hud-opacity": opacity / 100, "--hud-bg": background } as CSSProperties}
    >
      {shown.length === 0 ? (
        <p className="hud-empty" data-tauri-drag-region>
          —
        </p>
      ) : (
        shown.map((device) => {
          const name = device.model.trim() || device.product.trim() || device.brandLabel;
          const color = levelColor(device.percent, device.ok);
          const picture = (
            <DeviceArtwork
              kind={device.kind}
              image={device.image}
              catalogImage={device.catalogImage}
              photo={cardImageFor(deviceIdentity(device))}
              accent={brandAccent(device.brand)}
              title={name}
            />
          );
          return (
            <div
              key={device.deviceId || name}
              className="hud-row"
              data-tauri-drag-region
              style={{ "--level-color": color } as CSSProperties}
              title={name}
            >
              {hasDeviceSettings(device) ? (
                // A click on the picture opens the device's settings; the rest of the row still drags.
                <button
                  type="button"
                  className="hud-picture is-button"
                  aria-label={name}
                  onClick={() => void openDeviceSettings(deviceIdentity(device))}
                >
                  {picture}
                </button>
              ) : (
                <span className="hud-picture" data-tauri-drag-region>
                  {picture}
                </span>
              )}
              {/* The app's own battery, coloured up to the level and grey above it. */}
              <span
                className="hud-battery"
                data-tauri-drag-region
                data-charging={(device.charging && !device.full && device.percent != null) || undefined}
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
