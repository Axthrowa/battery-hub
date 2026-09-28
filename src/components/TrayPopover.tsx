// Copyright (c) 2026 AxthrowA. All rights reserved.
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { brandAccent } from "./BrandLogo";
import {
  EVENT_DEVICES,
  lastDevices,
  onEvent,
  openDashboardSettings,
  quitApp,
  showDashboard,
} from "../lib/bridge";
import type { DeviceReading, DeviceSnapshot } from "../lib/bridge";

function visible(snapshot: DeviceSnapshot | null): DeviceReading[] {
  return snapshot?.devices.filter((device) => device.ok || device.present) ?? [];
}

export function TrayPopover() {
  const { t } = useTranslation();
  const [devices, setDevices] = useState<DeviceReading[]>([]);

  useEffect(() => {
    void lastDevices().then((snapshot) => setDevices(visible(snapshot)));
    let unlisten = () => {};
    void onEvent<DeviceSnapshot>(EVENT_DEVICES, (snapshot) => setDevices(visible(snapshot))).then(
      (stop) => {
        unlisten = stop;
      },
    );
    return () => unlisten();
  }, []);

  return (
    <div className="tray-card">
      {devices.length === 0 ? (
        <p className="tray-card-empty">{t("trayEmpty")}</p>
      ) : (
        <ul className="tray-card-list">
          {devices.map((device) => {
            const name = device.model.trim() || device.product.trim() || device.brandLabel;
            const percent = device.ok ? device.percent : null;
            return (
              <li key={device.deviceId || `${device.vendorId}-${name}`}>
                <span className="tray-card-name">{name}</span>
                <span
                  className="tray-card-level"
                  style={{ color: percent !== null ? brandAccent(device.brand) : undefined }}
                >
                  {device.charging && !device.full ? "⚡ " : ""}
                  {percent !== null ? `${percent}%` : "—"}
                </span>
              </li>
            );
          })}
        </ul>
      )}
      <div className="tray-card-actions">
        <button type="button" onClick={() => void showDashboard()}>{t("trayShow")}</button>
        <button type="button" onClick={() => void openDashboardSettings()}>{t("traySettings")}</button>
        <button type="button" onClick={() => void quitApp()}>{t("trayQuit")}</button>
      </div>
    </div>
  );
}
