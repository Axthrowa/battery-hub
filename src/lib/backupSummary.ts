// Copyright (c) 2026 AxthrowA. All rights reserved.
import type { Settings } from "../context/SettingsContext";
import type tr from "../i18n/lang/tr";
import type { BackupSummary } from "./bridge";

type T = (key: string, options?: Record<string, unknown>) => string;

/** Existing labels, so a setting is named in the window's own words. Several
 *  keys share one label: the list stays short and the strings few. */
type Label = keyof typeof tr;
/** `gameProfiles` has a line of its own; the pictures are in the legacy map. A new
 *  setting without a label here does not compile. */
const LABELS: Record<Exclude<keyof Settings, "gameProfiles" | "backgroundImage" | "devicesImage">, Label> = {
  locale: "language",
  pollSeconds: "pollInterval",
  autostart: "autostart",
  globalShortcut: "shortcutTitle",
  ntfyServer: "pushTitle",
  pushChannel: "pushTitle",
  mqttHost: "mqttTitle",
  mqttPort: "mqttTitle",
  mqttTls: "mqttTitle",
  mqttUser: "mqttTitle",
  apiEnabled: "apiTitle",
  apiPort: "apiTitle",
  webhookTrigger: "webhookTitle",
  webhookEvents: "webhookTitle",
  offline: "offlineMode",
  autoUpdateCheck: "autoUpdateCheck",
  deviceReadOnly: "deviceReadOnly",
  experimentalDevices: "experimentalDevices",
  autoLearnDevices: "autoLearnDevices",
  theme: "tabAppearance",
  interfaceTheme: "tabAppearance",
  palette: "tabAppearance",
  chartStyle: "tabAppearance",
  translucent: "tabAppearance",
  accent: "tabAppearance",
  background: "tabAppearance",
  deviceColumns: "tabAppearance",
  hudEnabled: "hudEnabled",
  hudOpacity: "hudEnabled",
  hudColor: "hudEnabled",
  hudMode: "hudEnabled",
  hudHidden: "hudEnabled",
  notificationSound: "tabAlerts",
  notifyFull: "tabAlerts",
  notifyEighty: "tabAlerts",
  chargeReminder: "tabAlerts",
  deviceThresholds: "tabAlerts",
  soundSystemFull: "tabAlerts",
  soundSystemLow: "tabAlerts",
  soundFileFull: "tabAlerts",
  soundFileLow: "tabAlerts",
  gameMode: "tabAlerts",
  pushLow: "tabAlerts",
  pushFull: "tabAlerts",
  pushReminder: "tabAlerts",
  mutedDevices: "tabAlerts",
  deviceSounds: "tabAlerts",
  quietFrom: "tabAlerts",
  quietTo: "tabAlerts",
  trayIcons: "trayIconsTitle",
  trayKeepOffline: "trayIconsTitle",
  pinnedDevices: "devicesTitle",
  deviceOrder: "devicesTitle",
  hiddenDevices: "devicesTitle",
  audioSwitch: "audioTitle",
  audioOverrides: "audioTitle",
  audioFallback: "audioTitle",
};

/** Keys old backups carry in their settings that the settings no longer hold. */
const LEGACY: Record<string, Label> = {
  backgroundImage: "tabImages",
  devicesImage: "tabImages",
};

/** Marks, embeddings, overrides and isolates: a name must not carry its own direction past its end. */
const BIDI = /[\u061C\u200E\u200F\u202A-\u202E\u2066-\u2069]/g;
const SHOWN_DEVICES = 8;
const NAME_LENGTH = 60;

/** Own properties only: a key like "constructor" must not find anything on the prototype. */
const own = (map: object, key: string) => Object.prototype.hasOwnProperty.call(map, key);

/** Each label once, in the order first met; keys the app does not know are
 *  only counted, never printed (the file chose them). `gameProfiles` has a line of its own. */
function labelsOf(keys: string[], t: T): string[] {
  const labels = new Set<string>();
  let other = 0;
  for (const key of keys) {
    if (key === "gameProfiles") continue;
    const label = own(LABELS, key) ? LABELS[key as keyof typeof LABELS] : own(LEGACY, key) ? LEGACY[key] : null;
    if (label) labels.add(t(label));
    else other += 1;
  }
  return other ? [...labels, t("backupSummaryOther", { count: other })] : [...labels];
}

/** A name from the file as one short piece of text: control characters become
 *  spaces, and the bidi isolates keep its direction from leaking into the line. */
function deviceName(name: string): string {
  const clean = [...name.replace(/\p{Cc}/gu, " ").replace(BIDI, "").trim()];
  return `\u2068${clean.slice(0, NAME_LENGTH).join("")}${clean.length > NAME_LENGTH ? "…" : ""}\u2069`;
}

/** Whether the import would write anything. Settings kept as they are here do not count. */
export function changesAnything(summary: BackupSummary): boolean {
  return summary.changed.length > 0 || summary.devices.length > 0 || summary.images > 0;
}

/** The lines the window shows before an import: what changes, what stays. */
export function summaryLines(summary: BackupSummary, t: T): string[] {
  const lines: string[] = [];
  const changed = labelsOf(summary.changed, t);
  if (changed.length) lines.push(`${t("backupSummaryChanged")}: ${changed.join(", ")}`);
  if (summary.changed.includes("gameProfiles")) lines.push(t("backupSummaryGames"));
  if (summary.images > 0) lines.push(t("backupSummaryImages", { count: summary.images }));
  if (summary.devices.length) {
    const names = summary.devices.slice(0, SHOWN_DEVICES).map(deviceName);
    const rest = summary.devices.length - names.length;
    if (rest > 0) names.push(t("backupSummaryMore", { count: rest }));
    lines.push(`${t("backupSummaryDevices", { count: summary.devices.length })}: ${names.join(", ")}`);
  }
  if (!changesAnything(summary)) lines.push(t("backupSummaryNothing"));
  const kept = labelsOf(summary.kept, t);
  if (kept.length) lines.push(`${t("backupSummaryKept")}: ${kept.join(", ")}`);
  return lines;
}
