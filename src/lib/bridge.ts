// Copyright (c) 2026 AxthrowA. All rights reserved.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { UnlistenFn } from "@tauri-apps/api/event";
import type { CardKeys } from "./cardKeys";
import type { GameProfiles, GameStatus } from "./gameProfile";

export interface BatteryReading {
  ok: boolean;
  percent: number | null;
  charging: boolean;
  transport: string;
  product: string;
  error: string | null;
  donglePresent?: boolean;
  /** Unix epoch ms of the measurement itself, not of its delivery. */
  updatedAtMs: number;
}

/** Brand slug from the backend (razer, logitech, steelseries, …). */
export type DeviceBrand = string;

/** What a device is, when nobody has given it artwork. */
export type DeviceKind = "keyboard" | "mouse" | "headset" | "speaker" | "gamepad" | "device";

export type DeviceTrust = "proven" | "documented" | "standard" | "taught";

export interface DeviceReading {
  /** Stable identity supplied by Windows/device protocol; used across polls and reconnects. */
  deviceId: string;
  /** Exact local catalog entry, when hardware IDs or a known model name identify it. */
  catalogId?: string | null;
  /** How the catalog identified this model (for example, hardware ID or exact name). */
  identityConfidence?: "hardware" | "name" | null;
  /** Local catalog assets. User-selected artwork still takes priority. */
  catalogLogo?: string | null;
  catalogImage?: string | null;
  brand: DeviceBrand;
  brandLabel: string;
  /** Manufacturer and model as reported by the device/Windows metadata. */
  manufacturer: string;
  model: string;
  /** Windows device thumbnail/glyph URL or data URI, when one is available. */
  image: string | null;
  ok: boolean;
  percent: number | null;
  /** Range of the step a coarse device reported (a speaker counts 0–5); `percent` is the estimate inside it. */
  percentRange?: [number, number] | null;
  charging: boolean;
  transport: string;
  product: string;
  error: string | null;
  present: boolean;
  /** Read from a byte the user confirmed by sight. */
  taught: boolean;
  /** That byte has since stopped moving — shown, but not as a measurement. */
  unverified: boolean;
  /** 0-100, how far the level can be believed; below 50 `unverified` is set. */
  confidence?: number | null;
  /** Why it is doubted: "jump", "sourcesDisagree", "stale" (a taught byte gone still). */
  doubts?: string[];
  /** How far the reading can be trusted; see `devices/trust.rs`. */
  trust?: DeviceTrust;
  /** Which kind of source produced this: 40 vendor, 30 descriptor, 20 taught, 10 generic. */
  rank: number;
  /** USB ids of the hardware, 0 where the reader cannot say. */
  vendorId: number;
  productId: number;
  /** What the device is, for placeholder artwork. */
  kind: DeviceKind;
  /** On the cable with nothing left to take. */
  full: boolean;
  /** When Battery Hub observed the latest completed charge. */
  fullChargedAtMs?: number | null;
  /** Current full-to-recharge wall-clock runtime, or its final value. */
  batteryRuntimeMs?: number | null;
  /** Previous completed full-to-recharge runtime. */
  previousBatteryRuntimeMs?: number | null;
  /** Percentage points used since the recorded full charge. */
  consumedPercent?: number | null;
  /** Percentage points used during the previous completed cycle. */
  previousConsumedPercent?: number | null;
  /** Time actually in use (awake, off the cable) since the full charge. */
  batteryActiveMs?: number | null;
  /** The same for the previous completed cycle. */
  previousBatteryActiveMs?: number | null;
  /** Points used per time in use over the device's recent life. */
  drainPoints?: number | null;
  drainMs?: number | null;
  /** That drain by the mouse's report rate: Hz to [points, ms]. */
  drainByRate?: Record<string, [number, number]>;
  /** The same drain while each game ran, by executable. */
  drainByGame?: Record<string, [number, number]>;
  batteryRuntimeComplete?: boolean;
  /** The key the tray keeps this device's histories and warning level under. */
  historyKey?: string | null;
  /** The keys this card had in an older version, for moving its pictures and settings. */
  movedFrom?: CardKeys;
  /** The level this device warns below: its own, or its kind's default. */
  lowThreshold?: number | null;
  /** Hours of use per full charge lately, and the capacity that implies. Estimates. */
  hoursPerFull?: number | null;
  healthPercent?: number | null;
  /** When capacity should fall below 80%, from the cycle trend (an estimate). */
  healthFadeAtMs?: number | null;
  /** Firmware version, where the vendor protocol reports one. */
  firmware?: string | null;
  /** Sensor settings, for mice that let them be read back. */
  mouseConfig?: MouseConfig;
  /** The brand's own app is installed (src-tauri/src/firmware.rs). */
  vendorApp?: boolean;
  updatedAtMs: number;
}

export interface MouseConfig {
  /** Names the mouse to `setMouseSetting`. */
  target: string;
  /** DPI currently in effect. */
  dpi: number | null;
  /** Zero-based active stage, for mice that keep a stage table. */
  stage: number | null;
  /** One value per stage slot; 0 marks a slot that is switched off. */
  stages: number[];
  /** Accepted DPI values as [from, to, step] runs. */
  dpiRanges: [number, number, number][];
  pollingHz: number | null;
  pollingChoices: number[];
  /** Not stored on the mouse; Battery Hub re-applies it. */
  volatile: boolean;
  /** Writing has been proven on this vendor's hardware. */
  verified: boolean;
  /** Analog main buttons (Logitech HITS), left then right. */
  buttons: AnalogButton[];
}

export interface AnalogButton {
  /** Actuation point, 1 = shallowest. */
  actuation: number;
  /** Rapid trigger sensitivity, 1 = least sensitive. */
  rapidTrigger: number;
  /** Click haptic strength, 0 = off. */
  haptics: number;
  maxActuation: number;
  maxRapidTrigger: number;
  maxHaptics: number;
}

export interface AnalogChange {
  index: number;
  actuation?: number;
  rapidTrigger?: number;
  haptics?: number;
}

export interface MouseChange {
  dpi?: number;
  stage?: number;
  pollingHz?: number;
  button?: AnalogChange;
  /** Return the mouse to the profile in its own memory; never sent with the rest. */
  onboard?: boolean;
}

/** Settings for vendors whose protocol is documented but untested here. */
export const setExperimentalDevices = (enabled: boolean) =>
  safeInvoke<void>("set_experimental_devices", { enabled });

/** Never write a setting to any device, only read. */
export const setDeviceReadOnly = (enabled: boolean) =>
  safeInvoke<void>("set_device_read_only", { enabled });

/** What the passive learner is doing for one device it watches. */
export interface Learning {
  vendorId: number;
  productId: number;
  watching: number;
  falls: number;
  charged: boolean;
  hoursWatched: number;
  hoursNeeded: number;
  stopped: boolean;
}

export const assistantStatus = () => safeInvoke<Learning[]>("assistant_status");
export const assistantRetry = (vendorId: number, productId: number) =>
  safeInvoke<void>("assistant_retry", { vendorId, productId });

/** The device report as text, kept by the app: what is then saved or sent is exactly this one. */
export const deviceReportPreview = (names: boolean) => invoke<string>("device_report_preview", { names });
/**
 * Writes the device report to the desktop; resolves to its path. `names`: with
 * the names of paired Bluetooth devices. `previewed`: the one last shown.
 */
export const createDeviceReport = (names = false, previewed = false) =>
  invoke<string>("create_device_report", { names, previewed });

export interface ReportOutcome {
  path: string;
  sent: boolean;
  error: string | null;
}
/** Saves the report last shown to the desktop and sends it to the developer. */
export const sendDeviceReport = (names: boolean) => invoke<ReportOutcome>("send_device_report", { names });
export const deviceReportCanSend = () => invoke<boolean>("device_report_can_send");

/** Rejects with the mouse's reason, so the window can show it. */
export const setMouseSetting = (target: string, change: MouseChange) =>
  invoke<MouseConfig>("set_mouse_setting", { target, change });

/** What a Razer headset keeps in its own firmware; null for what it lacks. */
export interface RazerHeadsetSettings {
  eqEnabled: boolean | null;
  /** 0 Razer's tuning, 7 game, 8 music, 9 movie, 250-254 esports, 255 custom. */
  eqPreset: number | null;
  /** Ten bands of the custom preset, -5..5 dB. */
  eqBands: number[] | null;
  sidetone: boolean | null;
  /** 0..15. */
  sidetoneLevel: number | null;
  /** 0 never. */
  autoOffMinutes: number | null;
  doNotDisturb: boolean | null;
  /** 0 off, 1..10 cancelling, 255 ambient. */
  anc: number | null;
  micMuted: boolean | null;
  /** 0 off, 1 low, 2 high. */
  micSensitivity: number | null;
  /** 0 default, 1 boost, 2 broadcast, 3 conference. */
  micPreset: number | null;
  /** 0 off, otherwise the dongle light's mode. */
  dongleLight: number | null;
}

export const razerHeadsetSettings = (productId: number) =>
  invoke<RazerHeadsetSettings>("razer_headset_settings", { productId });
export const setRazerHeadsetSettings = (productId: number, settings: RazerHeadsetSettings) =>
  invoke<RazerHeadsetSettings>("set_razer_headset_settings", { productId, settings });

export interface DeviceSnapshot {
  devices: DeviceReading[];
  online: DeviceReading[];
  updatedAtMs: number;
  primary: BatteryReading;
}

export const isTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

/** Fixed stores only: Rust rejects any other file/key pair. Keeping store
 * access behind these commands avoids granting the WebView the store plugin's
 * unrestricted load/write capability. */
export type AppStoreFile = "settings.json" | "backgrounds.json" | "logos.json" | "card-images.json";

let held = false;
/** Every store write of this window goes through `openAppStore`. A backup import
 *  holds them, so the window's old copy cannot land on top of what it restores. */
export function holdStoreWrites(on: boolean) {
  held = on;
}

export function openAppStore(file: AppStoreFile) {
  return {
    get: async <T>(key: string): Promise<T | undefined> =>
      (await invoke<T | null>("app_store_get", { file, key })) ?? undefined,
    set: (key: string, value: unknown): Promise<void> =>
      held ? Promise.reject(new Error("Store writes are on hold.")) : invoke<void>("app_store_set", { file, key, value }),
    // app_store_set saves atomically before returning; kept for callers that
    // previously used the plugin-store get/set/save interface.
    save: async (): Promise<void> => {},
  };
}

export const EVENT_BATTERY = "battery://update";
export const EVENT_DEVICES = "devices://update";
/** Carries the identity of the device whose settings to show. */
export const EVENT_OPEN_DEVICE_SETTINGS = "ui://open-device-settings";

async function safeInvoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T | null> {
  if (!isTauri) return null;
  try {
    return await invoke<T>(cmd, args);
  } catch (err) {
    console.error(`invoke ${cmd} failed`, err);
    return null;
  }
}

export const lastReading = () => safeInvoke<BatteryReading | null>("last_reading");
export const lastDevices = () => safeInvoke<DeviceSnapshot | null>("last_devices");
export const requestRefresh = () => safeInvoke<void>("refresh_now");
export const setPollSeconds = (seconds: number) => safeInvoke<void>("set_poll_seconds", { seconds });
export type NotificationStatus = "enabled" | "disabled" | "unknown";
/** Whether Windows currently permits Battery Hub to display notifications. */
export const getNotificationStatus = () => safeInvoke<NotificationStatus>("notification_status");
/** Which notification a sound belongs to. */
export type SoundKind = "full" | "low";

/** Whether the toasts Rust raises are allowed to make a sound. */
export const setNotificationSound = (enabled: boolean) =>
  safeInvoke<void>("set_notification_sound", { enabled });

/**
 * Hand Rust a WAV to play with notifications, or `null` to go back to Windows'
 * own chime. Resolves to `null` when it was stored, or to the reason it was
 * refused — a wrong format is worth saying out loud rather than storing a file
 * that would silently never play.
 */
export async function setNotificationSoundFile(
  kind: SoundKind,
  bytes: number[] | null,
): Promise<string | null> {
  if (!isTauri) return null;
  try {
    await invoke("set_notification_sound_file", { kind, data: bytes });
    return null;
  } catch (err) {
    return String(err);
  }
}

/** Play what a notification would play, without waiting for one. */
export const testNotificationSound = (kind: SoundKind) =>
  safeInvoke<void>("test_notification_sound", { kind });
export const closeToTray = () => safeInvoke<void>("close_to_tray");

export interface UpdateInfo {
  version: string;
  currentVersion: string;
  notes: string | null;
  /** Publication time, Unix milliseconds. */
  dateMs: number | null;
}

export type UpdatePhase = "idle" | "checking" | "downloading" | "installing";

export interface UpdateStatus {
  phase: UpdatePhase;
  /** Bytes downloaded and the size, while downloading. */
  downloaded: number;
  total: number | null;
  /** The last check or install that failed. */
  error: string | null;
  autoCheck: boolean;
  currentVersion: string;
  available: UpdateInfo | null;
  lastCheckMs: number | null;
  /** Installed by the setup program, so it can replace itself in place. */
  installable: boolean;
}

/** The tray process checks once a day; the panel only reads what it found. */
export const getUpdateStatus = () => safeInvoke<UpdateStatus>("update_status");
export const setAutoUpdateCheck = (enabled: boolean) =>
  safeInvoke<void>("set_auto_update_check", { enabled });
/** Rejects with the reason, so the panel can show it. */
export const checkForUpdate = () => invoke<UpdateStatus>("check_for_update");
/** Ends this process on success: the setup program takes over and restarts it. */
export const installUpdate = () => invoke<void>("install_update");
export const openReleasesPage = () => safeInvoke<void>("open_releases_page");
/** The tray's updater state, pushed to every window as it changes. */
export const EVENT_UPDATE = "update://status";

/** What Settings → Alerts holds that the tray needs with the window closed. */
export interface AlertSettings {
  notifyFull: boolean;
  notifyEighty: boolean;
  chargeReminder: boolean;
  /** By history key; a device missing here uses its kind's default. */
  deviceThresholds: Record<string, number>;
  soundSystemFull: string | null;
  soundSystemLow: string | null;
  /** Hold toasts back during full-screen games; only a critical level speaks. */
  gameMode: boolean;
  /** Phone notifications: the channel and which alerts go to it. Keys are kept apart. */
  pushChannel: PushChannel;
  ntfyServer: string;
  pushLow: boolean;
  pushFull: boolean;
  pushReminder: boolean;
  /** Card identity to history key; these devices stay out of the tray and its alerts. */
  hiddenDevices: Record<string, string>;
  mutedDevices: string[];
  deviceSounds: Record<string, string>;
  quietFrom: number | null;
  quietTo: number | null;
  mqttHost: string;
  mqttPort: number;
  mqttTls: boolean;
  mqttUser: string;
  offline: boolean;
  trayIcons: TrayIcons;
  trayKeepOffline: boolean;
  /** Card identities; "pinned" tray icons are drawn for these. */
  pinnedDevices: string[];
  /** A smart-plug address told about charge events; see `webhook.rs`. */
  webhookTrigger: WebhookTrigger;
  webhookEvents: WebhookEvent[];
}

export type WebhookTrigger = "off" | "eighty" | "full";
export const WEBHOOK_EVENTS = ["eighty", "full", "low", "connected", "disconnected"] as const;
export type WebhookEvent = (typeof WEBHOOK_EVENTS)[number];
/** Sends a test event to the address. Rejects with the reason. */
/** Tests the address typed, or the stored one when `url` is empty. */
export const testWebhook = (url: string) => invoke<void>("test_webhook", { url: url || null });

export type PushChannel = "off" | "ntfy" | "pushover";
export type PushSecretName = "ntfyTopic" | "pushoverToken" | "pushoverUser" | "apiToken" | "webhookUrl" | "webhookSecret" | "mqttPassword";
export interface PushSecretStatus {
  ntfyTopic: boolean;
  pushoverToken: boolean;
  pushoverUser: boolean;
  apiToken: boolean;
  webhookUrl: boolean;
  /** A saved webhook address is not called; Settings says why. */
  webhookRefused: boolean;
  webhookSecret: boolean;
  mqttPassword: boolean;
}
/** Which secrets Credential Manager holds, never their values. */
export const pushSecretStatus = () => safeInvoke<PushSecretStatus>("push_secret_status");
/** Stores a secret in Credential Manager ("" clears it). Rejects with the reason. */
export const setPushSecret = (name: PushSecretName, value: string) =>
  invoke<void>("set_push_secret", { name, value });
/** Sends a test message. Rejects with what went wrong. */
export const testPush = () => invoke<void>("test_push");

/** The local API, as Settings → General sets it. */
export interface ApiConfig {
  enabled: boolean;
  port: number;
}
export interface AudioOutput {
  id: string;
  name: string;
  default: boolean;
}
/** Windows' audio outputs, and the one a headset of this name matches. Rejects with the reason. */
export const audioOutputs = (name: string, brand: string) =>
  invoke<{ outputs: AudioOutput[]; matched: string | null }>("audio_outputs", { name, brand });
/** Opens, closes or re-tints the always-on-top HUD. */
/** The mini HUD: on/off, opacity in percent, background as 0xRRGGBB. */
export interface HudConfig {
  enabled: boolean;
  opacity: number;
  color: number;
}

export const setHud = (config: HudConfig) => safeInvoke<void>("set_hud", { config });
/** Game profiles go to the tray at once; it applies them with the window closed. */
export const setGameProfiles = (settings: GameProfiles) => safeInvoke<void>("set_game_profiles", { settings });
export const gameProfileStatus = () => safeInvoke<GameStatus>("game_profile_status");
export const EVENT_GAME_PROFILE = "game://profile";
/** Drop a game found on its own from the detected list. */
export const forgetDetectedGame = (exe: string) => safeInvoke<void>("forget_detected_game", { exe });

export const setAudioSettings = (settings: { enabled: boolean; overrides: Record<string, string>; fallback: string | null }) =>
  safeInvoke<void>("set_audio_settings", { settings });

/** Exactly what sharing a learned device sends, for the consent step. Rejects with the reason. */
export const learnedSharePreview = (id: string) => invoke<string>("learned_share_preview", { id });
/** Sends it to the community catalogue. Rejects with the reason. */
export const shareLearnedDevice = (id: string) => invoke<void>("share_learned_device", { id });

/** Starts, moves or stops the server. Rejects with the reason (a port in use). */
export const setApiConfig = (config: ApiConfig) => invoke<void>("set_api_config", { config });
export type TrayIcons = "single" | "pinned" | "all";
export const setAlertSettings = (settings: AlertSettings) =>
  safeInvoke<void>("set_alert_settings", { settings });

/** One device's readings over the last `days` days: [seconds, percent, charging]. */
export const batteryHistory = (key: string, days: number) =>
  safeInvoke<[number, number, number][]>("battery_history", { key, days });

/** The Windows sounds an alert can use on this machine. */
/** Connects to the broker and publishes now; resolves to the number of devices sent. */
export const testMqtt = () => invoke<number>("test_mqtt");
export const systemSounds = () => safeInvoke<string[]>("system_sounds");
/** Hold alert toasts for `minutes` (0 ends it); resolves to the end, ms since the epoch. */
export const snoozeAlerts = (minutes: number) => safeInvoke<number>("snooze_alerts", { minutes });
export const snoozedUntil = () => safeInvoke<number>("snoozed_until");

/** Saves the history and charge CSVs to the desktop; resolves to their paths. Rejects with the reason. */
/** One month of a device's long-term record (src-tauri/src/samples.rs → Month). */
export interface HistoryMonth {
  month: string;
  lowest: number;
  highest: number;
  health: number | null;
  days: number;
}
export const longHistory = (key: string) => safeInvoke<HistoryMonth[]>("long_history", { key });
export const exportCsv = (key?: string) => invoke<string[]>("export_csv", { key: key ?? null });
/** Settings, card pictures and taught devices in one file on the desktop; no secrets. */
export const exportBackup = () => invoke<string>("export_backup");
/** Replaces settings and pictures from a backup and adds its taught devices. */
export const importBackup = (content: string) => invoke<void>("import_backup", { content });

/** What importing a backup would do, by name only (src-tauri/src/backup.rs `Summary`); nothing is written. */
export interface BackupSummary {
  changed: string[];
  kept: string[];
  devices: string[];
  images: number;
}
export const previewBackup = (content: string) => invoke<BackupSummary>("preview_backup", { content });

/** Registers the global shortcut ("" turns it off). Rejects with the reason; the old one then stays. */
export const setGlobalShortcut = (shortcut: string) => invoke<void>("set_global_shortcut", { shortcut });

/** The maker's stated battery life in hours, when the product database has it. */
export const deviceRatedHours = (brand: string, model: string) =>
  safeInvoke<number | null>("device_rated_hours", { brand, model });

/** Where "low" starts for a device: what the tray says, or 20% before it has said. */
export function lowThresholdOf(device: Pick<DeviceReading, "lowThreshold">): number {
  return device.lowThreshold ?? 20;
}

/** Low means below the device's own warning level, as the tray's toast does. */
export function isLow(device: Pick<DeviceReading, "ok" | "percent" | "lowThreshold">): boolean {
  return device.ok && device.percent !== null && device.percent < lowThresholdOf(device);
}

/** A byte the scan believes could be a state of charge. */
export interface CandidateValue {
  usagePage: number;
  /** Pins the value to the collection the scan read it from. */
  usage: number;
  interface: number;
  reportId: number;
  byteOffset: number;
  percent: number;
}

export interface DeviceCandidate {
  id: string;
  name: string;
  vendorId: number;
  productId: number;
  /** Already reported through a standard battery field. */
  automatic: boolean;
  added: boolean;
  values: CandidateValue[];
}

export interface LearnedDevice {
  id: string;
  name: string;
  vendorId: number;
  productId: number;
  usagePage: number;
  reportId: number;
  byteOffset: number;
  maxValue: number;
  /** Absent on devices taught before the collection was recorded. */
  interface?: number | null;
  usage?: number | null;
}

export const scanDevices = () => safeInvoke<DeviceCandidate[]>("scan_devices");
export const learnedDevices = () => safeInvoke<LearnedDevice[]>("learned_devices");
/** `renamed`: the card's old and new keys, when a device in the list got another name. Rejects when it was not saved. */
export const addLearnedDevice = (device: LearnedDevice) =>
  invoke<{ devices: LearnedDevice[]; renamed: [CardKeys, CardKeys] | null }>("add_learned_device", { device });
export const removeLearnedDevice = (id: string) =>
  safeInvoke<LearnedDevice[]>("remove_learned_device", { id });

export const showDashboard = () => safeInvoke<void>("show_dashboard");
export const openDashboardSettings = () => safeInvoke<void>("open_dashboard_settings");
export const takePendingDeviceSettings = () => safeInvoke<string | null>("take_pending_device_settings");

/** What G HUB says about a device's firmware (src-tauri/src/devices/ghub.rs). */
export interface GhubFirmware {
  entityId: string;
  name: string;
  current: string | null;
  available: string | null;
  state: string;
  blocker: string;
  releaseNotes: string;
  receiverEntityId: string | null;
}
export interface FirmwareInfo {
  vendorApp: string | null;
  ghub: GhubFirmware | null;
}
export const firmwareStatus = (brand: string, productId: number, name: string, check: boolean) =>
  isTauri ? invoke<FirmwareInfo>("firmware_status", { brand, productId, name, check }) : Promise.resolve(null);
export const startFirmwareUpdate = (productId: number, name: string) =>
  invoke<void>("start_firmware_update", { productId, name });
export const openVendorApp = (brand: string) => invoke<void>("open_vendor_app", { brand });
export const quitApp = () => safeInvoke<void>("quit_app");

export const applyLocalization = (locale: string) => safeInvoke<void>("apply_localization", { locale });

export async function onEvent<T>(
  name: string,
  handler: (payload: T) => void,
): Promise<UnlistenFn> {
  if (!isTauri) return () => {};
  return listen<T>(name, (event) => handler(event.payload));
}

/** Whether the level is an estimate inside a reported step. */
export function isEstimated(device: Pick<DeviceReading, "percentRange" | "full">): boolean {
  const range = device.percentRange;
  return !!range && range[0] !== range[1] && !device.full;
}

/** The level as text, without the % sign: "~84" for an estimate inside a step. */
export function levelNumber(device: Pick<DeviceReading, "percent" | "percentRange" | "full">): string | null {
  if (device.percent === null) return null;
  return isEstimated(device) ? `~${device.percent}` : String(device.percent);
}
