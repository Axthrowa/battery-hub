// Copyright (c) 2026 AxthrowA. All rights reserved.
import { useEffect, useState } from "react";
import type { CSSProperties } from "react";
import { useTranslation } from "react-i18next";
import { brandAccent } from "./BrandLogo";
import { levelColor } from "./BatteryRing";
import { DeviceArtwork } from "./DeviceArtwork";
import {
  EVENT_DEVICES,
  isTauri,
  lastDevices,
  onEvent,
  openDashboardSettings,
  quitApp,
  showDashboard,
} from "../lib/bridge";
import { levelNumber, type DeviceReading, type DeviceSnapshot } from "../lib/bridge";
import { TransportIcon } from "./TransportIcon";
import { deviceIdentity } from "../lib/identity";
import { useCardImages } from "../lib/images";
import { arrangeCards } from "../lib/deviceOrder";
import { useSettings } from "../context/SettingsContext";

function visible(snapshot: DeviceSnapshot | null): DeviceReading[] {
  return snapshot?.devices.filter((device) => device.ok || device.present) ?? [];
}

function ShowIcon() {
  return (
    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={1.9} strokeLinecap="round" strokeLinejoin="round" aria-hidden>
      <rect x="3" y="4" width="18" height="14" rx="2.5" />
      <path d="M8 21h8" />
    </svg>
  );
}

function SettingsIcon() {
  return (
    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={1.9} strokeLinecap="round" aria-hidden>
      <path d="M4 7h10M18 7h2M4 17h2M10 17h10" />
      <circle cx="16" cy="7" r="2.2" />
      <circle cx="8" cy="17" r="2.2" />
    </svg>
  );
}

function QuitIcon() {
  return (
    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={1.9} strokeLinecap="round" aria-hidden>
      <path d="M12 3v8" />
      <path d="M6.6 6.6a8 8 0 1 0 10.8 0" />
    </svg>
  );
}

export function TrayPopover() {
  const { t } = useTranslation();
  const [devices, setDevices] = useState<DeviceReading[]>([]);
  const { cardImageFor } = useCardImages();
  const { settings } = useSettings();
  const shown = arrangeCards(devices, deviceIdentity, settings.pinnedDevices, settings.hiddenDevices).shown;

  // `npm run dev` with ?preview=1#tray: the sample devices, to lay the card out.
  useEffect(() => {
    if (!import.meta.env.DEV || isTauri) return;
    if (!new URLSearchParams(window.location.search).has("preview")) return;
    void import("../lib/previewDevices").then((mod) => setDevices(visible(mod.previewDevices())));
  }, []);

  useEffect(() => {
    // The card window is hidden, not closed, between uses: read the latest
    // snapshot each time it comes back instead of trusting what it last heard.
    const reload = () => void lastDevices().then((snapshot) => setDevices(visible(snapshot)));
    const onVisible = () => {
      if (document.visibilityState === "visible") reload();
    };
    reload();
    window.addEventListener("focus", reload);
    document.addEventListener("visibilitychange", onVisible);
    let cancelled = false;
    let unlisten = () => {};
    void onEvent<DeviceSnapshot>(EVENT_DEVICES, (snapshot) => setDevices(visible(snapshot))).then(
      (stop) => {
        // Unmounted before the listener was registered: drop it straight away.
        if (cancelled) stop();
        else unlisten = stop;
      },
    );
    return () => {
      cancelled = true;
      unlisten();
      window.removeEventListener("focus", reload);
      document.removeEventListener("visibilitychange", onVisible);
    };
  }, []);


  return (
    <div className="tray-card">
      <header className="tray-card-head">
        <span className="tray-card-title">{t("appName")}</span>
        <span className="tray-card-count">{shown.length}</span>
      </header>
      {shown.length === 0 ? (
        <p className="tray-card-empty">{t("trayEmpty")}</p>
      ) : (
        <ul className="tray-card-list">
          {shown.map((device) => {
            const name = device.model.trim() || device.product.trim() || device.brandLabel;
            const percent = device.ok ? device.percent : null;
            const accent = brandAccent(device.brand);
            const color = levelColor(percent, device.ok);
            const photo =
              cardImageFor(deviceIdentity(device)) ??
              cardImageFor(device.deviceId.trim()) ??
              cardImageFor(device.product.trim());
            const status = !device.ok
              ? t("detected")
              : device.full
                ? t("fullyCharged")
                : device.charging
                  ? t("charging")
                  : device.transport
                    ? <TransportIcon transport={device.transport} />
                    : device.brandLabel;
            return (
              <li
                key={device.deviceId || `${device.vendorId}-${name}`}
                className="tray-device"
                data-state={!device.ok ? "detected" : device.full ? "full" : device.charging ? "charging" : "normal"}
                style={{ "--device-accent": accent, "--level-color": color } as CSSProperties}
              >
                <DeviceArtwork
                  kind={device.kind}
                  image={device.image}
                  catalogImage={device.catalogImage}
                  photo={photo}
                  accent={accent}
                  title={name}
                />
                <div className="tray-device-body">
                  <div className="tray-device-row">
                    <span className="tray-device-name" title={name}>{name}</span>
                    <span className="tray-device-level">
                      {device.charging && !device.full ? <span className="tray-device-bolt">⚡</span> : null}
                      {percent !== null ? `${levelNumber(device)}%` : "—"}
                    </span>
                  </div>
                  <span className="tray-device-bar" aria-hidden>
                    <span style={{ width: `${percent ?? 0}%` }} />
                  </span>
                  <span className="tray-device-status">{status}</span>
                </div>
              </li>
            );
          })}
        </ul>
      )}
      <div className="tray-card-actions">
        <button type="button" onClick={() => void showDashboard()}>
          <ShowIcon />
          {t("trayShow")}
        </button>
        <button type="button" onClick={() => void openDashboardSettings()}>
          <SettingsIcon />
          {t("traySettings")}
        </button>
        <button type="button" className="is-quit" onClick={() => void quitApp()}>
          <QuitIcon />
          {t("trayQuit")}
        </button>
      </div>
    </div>
  );
}
