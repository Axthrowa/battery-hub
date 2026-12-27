// Copyright (c) 2026 AxthrowA. All rights reserved.
import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { BACKGROUNDS, CHART_STYLES, DEFAULT_ACCENT, DEFAULT_BACKGROUND, PALETTES } from "../i18n/resources";
import type { Background, ChartStyle, Locale, Palette } from "../i18n/resources";
import { WEBHOOK_EVENTS } from "../lib/bridge";
import type { PushChannel, TrayIcons, WebhookEvent, WebhookTrigger } from "../lib/bridge";
import { loadLanguage } from "../i18n";
import { isLocale } from "../i18n/locales";
import { sanitizePinned } from "../lib/deviceOrder";
import { DEFAULT_GAME_PROFILES, sanitizeGameProfiles } from "../lib/gameProfile";
import type { GameProfiles } from "../lib/gameProfile";
import {
  applyLocalization,
  isTauri,
  openAppStore,
  setDeviceReadOnly,
  setExperimentalDevices,
  setAlertSettings,
  setAudioSettings,
  setAutoUpdateCheck,
  setGameProfiles,
  setHud,
  setNotificationSound,
  setPollSeconds,
} from "../lib/bridge";

/** `system` follows the Windows light/dark setting. */
export type Theme = "system" | "dark" | "light";
export type InterfaceTheme =
  | "classic"
  | "glass"
  | "studio"
  | "compact"
  | "mosaic"
  | "signal"
  | "folio"
  | "neon"
  | "zen"
  | "hud"
  | "brutal";

export interface Settings {
  locale: Locale;
  pollSeconds: number;
  autostart: boolean;
  theme: Theme;
  interfaceTheme: InterfaceTheme;
  /** The colour theme, from `PALETTES`. */
  palette: Palette;
  /** How the statistics window draws the history. */
  chartStyle: ChartStyle;
  /** Panels see-through like the glass style, in whichever style is chosen. */
  translucent: boolean;
  /** The always-on-top mini HUD window and its opacity (30–100). */
  hudEnabled: boolean;
  hudOpacity: number;
  /** The HUD's background, #rrggbb. */
  hudColor: string;
  /** Every chosen device, or only the one with the least battery. */
  hudMode: HudMode;
  /** Card identities left out of the HUD. */
  hudHidden: string[];
  deviceColumns: 1 | 2;
  /** Hex from `ACCENTS`, or any colour previously stored. */
  accent: string;
  /** Which ground the panel is drawn on — see `styles.css`. */
  background: Background;
  notificationSound: boolean;
  /** Only read devices: no setting is written to any of them. */
  deviceReadOnly: boolean;
  /** Offer settings for devices whose protocol is not proven on hardware. */
  experimentalDevices: boolean;
  /** Watch devices with no level and learn their battery byte by themselves. */
  autoLearnDevices: boolean;
  /** Let the tray process look for a new version once a day. */
  autoUpdateCheck: boolean;
  /** Toast when a charge completes, and (optionally) when it passes 80%. */
  notifyFull: boolean;
  notifyEighty: boolean;
  /** Evening toast when a device will not last until tomorrow evening. */
  chargeReminder: boolean;
  /** Each device's own warning level, by history key. */
  deviceThresholds: Record<string, number>;
  /** A Windows sound for each alert, used when no file is chosen. */
  soundSystemFull: string | null;
  soundSystemLow: string | null;
  /** Hold toasts back while a full-screen game runs. */
  gameMode: boolean;
  /** Opens the tray card from anywhere; "" is off. Registered by the tray. */
  globalShortcut: string;
  /** The local API on 127.0.0.1 (off by default) and its optional token. */
  apiEnabled: boolean;
  apiPort: number;
  /** Phone notifications; the topic and keys are in Credential Manager, not here. */
  pushChannel: PushChannel;
  ntfyServer: string;
  pushLow: boolean;
  pushFull: boolean;
  pushReminder: boolean;
  /** Move Windows' audio output to a headset that comes on (off by default). */
  audioSwitch: boolean;
  /** The output picked by hand for a headset, by history key. */
  audioOverrides: Record<string, string>;
  /** Output to move to when a headset goes off, while that output is on; null = the one before. */
  audioFallback: { id: string; name: string } | null;
  /** The mouse's report rate per game; see `lib/gameProfile.ts`. */
  gameProfiles: GameProfiles;
  /** Cards shown first, by card identity. */
  pinnedDevices: string[];
  /** Card identities in the order the user dragged them into. */
  deviceOrder: string[];
  /** Cards kept out of sight, card identity to history key: the tray leaves
   *  them out of its icon and its alerts too. */
  hiddenDevices: Record<string, string>;
  /** History keys whose toasts and phone alerts are off. */
  mutedDevices: string[];
  /** By history key: a Windows sound name or "silent". */
  deviceSounds: Record<string, string>;
  /** Quiet hours, minutes after midnight; both null when off. */
  quietFrom: number | null;
  quietTo: number | null;
  /** MQTT broker for Home Assistant; "" is off. The password is in Credential Manager. */
  mqttHost: string;
  mqttPort: number;
  mqttTls: boolean;
  mqttUser: string;
  /** Nothing leaves this PC: no update check, pictures, alerts or reports. */
  offline: boolean;
  /** Tray: the app icon alone, plus one per pinned device, or one per device. */
  trayIcons: TrayIcons;
  trayKeepOffline: boolean;
  /** Smart plug / home automation: the address and which charge event. */
  webhookTrigger: WebhookTrigger;
  /** Since 0.4.0; an older file has only `webhookTrigger`, read as one event. */
  webhookEvents: WebhookEvent[];
  /** Names of the chosen sound files, for showing which is which. The files
   *  themselves live beside the settings, written by Rust. */
  soundFileFull: string | null;
  soundFileLow: string | null;
  /** Cropped data URIs — see `lib/images.ts`. */
  backgroundImage: string | null;
  devicesImage: string | null;
}

const DEFAULTS: Settings = {
  locale: "tr",
  pollSeconds: 60,
  autostart: false,
  theme: "dark",
  interfaceTheme: "classic",
  palette: "default",
  chartStyle: "line",
  translucent: false,
  hudEnabled: false,
  hudOpacity: 85,
  hudColor: "#080d14",
  hudMode: "all",
  hudHidden: [],
  deviceColumns: 2,
  accent: DEFAULT_ACCENT,
  background: DEFAULT_BACKGROUND,
  notificationSound: true,
  deviceReadOnly: false,
  experimentalDevices: false,
  autoLearnDevices: true,
  autoUpdateCheck: true,
  notifyFull: true,
  notifyEighty: false,
  chargeReminder: true,
  deviceThresholds: {},
  soundSystemFull: null,
  soundSystemLow: null,
  gameMode: true,
  globalShortcut: "Ctrl+Alt+B",
  apiEnabled: false,
  apiPort: 47821,
  pushChannel: "off",
  ntfyServer: "https://ntfy.sh",
  pushLow: true,
  pushFull: false,
  pushReminder: true,
  audioSwitch: false,
  audioOverrides: {},
  audioFallback: null,
  gameProfiles: DEFAULT_GAME_PROFILES,
  pinnedDevices: [],
  deviceOrder: [],
  hiddenDevices: {},
  mutedDevices: [],
  deviceSounds: {},
  quietFrom: null,
  quietTo: null,
  mqttHost: "",
  mqttPort: 0,
  mqttTls: false,
  mqttUser: "",
  offline: false,
  trayIcons: "single",
  trayKeepOffline: false,
  webhookTrigger: "off",
  webhookEvents: [],
  soundFileFull: null,
  soundFileLow: null,
  backgroundImage: null,
  devicesImage: null,
};

const DARK_QUERY = "(prefers-color-scheme: dark)";

function prefersDark() {
  return typeof window !== "undefined" && window.matchMedia(DARK_QUERY).matches;
}

/** Hand the theme to the document: CSS does the rest, keyed off `data-theme`. */
function paint(settings: Settings) {
  const root = document.documentElement;
  root.dataset.theme =
    settings.theme === "system" ? (prefersDark() ? "dark" : "light") : settings.theme;
  root.dataset.ui = settings.interfaceTheme;
  root.dataset.palette = settings.palette;
  root.dataset.translucent = String(settings.translucent);
  root.dataset.deviceColumns = String(settings.deviceColumns);
  // A picture wins over the chosen ground; without one the ground stands.
  root.dataset.bg = settings.backgroundImage ? "image" : settings.background;
  root.style.setProperty("--bh-accent", settings.accent);
  root.style.setProperty(
    "--bh-image",
    settings.backgroundImage ? `url("${settings.backgroundImage}")` : "none",
  );
}

/**
 * Paint what was stored before React renders anything.
 *
 * Settings arrive asynchronously — localStorage first, then the Tauri store —
 * and an effect only runs after the first frame is on screen. Someone who chose
 * the light theme would watch the panel open dark and flip, every launch. The
 * stored value is enough to get the first frame right.
 */
export function applyStoredTheme() {
  paint(readLocal());
}

/** The language of the last session, known before the store is read. */
export function storedLocale(): Locale {
  return readLocal().locale;
}
const STORE_FILE = "settings.json";
const STORE_KEY = "settings";
/**
 * The two pictures live in a file of their own: they are nearly all of the
 * settings' size, and every settings change used to rewrite them.
 */
const IMAGES_FILE = "backgrounds.json";
const IMAGES_KEY = "backgrounds";

type Images = Pick<Settings, "backgroundImage" | "devicesImage">;

function imagesOf(value: unknown): Images {
  const fields = (value && typeof value === "object" ? value : {}) as Record<string, unknown>;
  return { backgroundImage: dataUri(fields.backgroundImage), devicesImage: dataUri(fields.devicesImage) };
}

/** The settings as stored: the pictures are dropped by JSON.stringify. */
function withoutImages(settings: Settings) {
  return { ...settings, backgroundImage: undefined, devicesImage: undefined };
}

export type StoreHandle = {
  get: <T>(key: string) => Promise<T | undefined>;
  set: (key: string, value: unknown) => Promise<void>;
  save: () => Promise<void>;
};

/** The settings were read, but the pictures of an old version could not be moved to their own file. */
export class PicturesNotMoved extends Error {}

/** The stored settings with their pictures. Settings written by 0.5.9 or
 *  older, or restored from such a backup, still hold the pictures: move them out. */
export async function loadStored(store: StoreHandle, imageStore: StoreHandle, fallback: Settings): Promise<Settings> {
  const stored = await store.get<Settings>(STORE_KEY);
  const loaded = stored ? sanitize(stored) : fallback;
  const inSettings = imagesOf(stored);
  if (inSettings.backgroundImage || inSettings.devicesImage) {
    try {
      // Laid over the ones already there: these settings may hold only one of the two.
      const here = imagesOf(await imageStore.get<Images>(IMAGES_KEY));
      const images: Images = {
        backgroundImage: inSettings.backgroundImage ?? here.backgroundImage,
        devicesImage: inSettings.devicesImage ?? here.devicesImage,
      };
      await imageStore.set(IMAGES_KEY, images);
      await store.set(STORE_KEY, withoutImages(loaded));
      return { ...loaded, ...images };
    } catch (err) {
      throw new PicturesNotMoved(String(err));
    }
  }
  return { ...loaded, ...imagesOf(await imageStore.get<Images>(IMAGES_KEY)) };
}

/** Whether a change writes the pictures: when it changes one, or while they
 *  have not been saved to their own file yet (else a change made before the
 *  move would leave them nowhere). */
export function savesPictures(patch: Partial<Settings>, saved: boolean) {
  return "backgroundImage" in patch || "devicesImage" in patch || !saved;
}

/** Pictures first: a failure there leaves the settings file as it was. */
export async function saveStored(store: StoreHandle, imageStore: StoreHandle | null, next: Settings, images: boolean) {
  if (images && imageStore) await imageStore.set(IMAGES_KEY, imagesOf(next));
  await store.set(STORE_KEY, withoutImages(next));
}

/** All the chosen devices, only the one with the least battery left, or one at a time in turn (src-tauri/src/hud.rs). */
export type HudMode = "all" | "lowest" | "cycle";

interface SettingsContextValue {
  settings: Settings;
  ready: boolean;
  update: (patch: Partial<Settings>) => Promise<void>;
  /** Writes the settings the window runs with to the store; unlike `update`, a failure rejects. */
  flush: () => Promise<void>;
}

const SettingsContext = createContext<SettingsContextValue | null>(null);

function fileName(value: unknown): string | null {
  return typeof value === "string" && value.trim() ? value.slice(0, 120) : null;
}

/** Whole percentages from 5 to 90, keyed by history key; anything else is dropped. */
function thresholds(value: unknown): Record<string, number> {
  if (!value || typeof value !== "object") return {};
  const out: Record<string, number> = {};
  for (const [key, level] of Object.entries(value as Record<string, unknown>)) {
    if (typeof level === "number" && Number.isInteger(level) && level >= 5 && level <= 90) out[key] = level;
  }
  return out;
}

/** String to string, short entries only; anything else is dropped. */
function stringMap(value: unknown): Record<string, string> {
  if (!value || typeof value !== "object") return {};
  const out: Record<string, string> = {};
  for (const [key, item] of Object.entries(value as Record<string, unknown>)) {
    if (typeof item === "string" && item.length <= 200 && key.length <= 200) out[key] = item;
  }
  return out;
}

function audioFallback(value: unknown): { id: string; name: string } | null {
  const v = value as { id?: unknown; name?: unknown } | null;
  return v && typeof v.id === "string" && v.id && v.id.length <= 300 && typeof v.name === "string"
    ? { id: v.id, name: v.name.slice(0, 120) }
    : null;
}

function minuteOfDay(value: unknown): number | null {
  return typeof value === "number" && Number.isInteger(value) && value >= 0 && value < 1440 ? value : null;
}

function dataUri(value: unknown): string | null {
  return typeof value === "string" && value.startsWith("data:image/") ? value : null;
}

function sanitize(raw: unknown): Settings {
  const value = (raw ?? {}) as Partial<Settings>;
  return {
    locale: isLocale(value.locale) ? value.locale : DEFAULTS.locale,
    pollSeconds:
      typeof value.pollSeconds === "number" && value.pollSeconds >= 5
        ? Math.min(3600, Math.round(value.pollSeconds))
        : DEFAULTS.pollSeconds,
    autostart: Boolean(value.autostart),
    theme:
      value.theme === "light" || value.theme === "system" || value.theme === "dark"
        ? value.theme
        : DEFAULTS.theme,
    interfaceTheme:
      value.interfaceTheme === "glass" ||
      value.interfaceTheme === "studio" ||
      value.interfaceTheme === "compact" ||
      value.interfaceTheme === "mosaic" ||
      value.interfaceTheme === "signal" ||
      value.interfaceTheme === "folio" ||
      value.interfaceTheme === "neon" ||
      value.interfaceTheme === "zen" ||
      value.interfaceTheme === "hud" ||
      value.interfaceTheme === "brutal"
        ? value.interfaceTheme
        : DEFAULTS.interfaceTheme,
    palette: PALETTES.some((item) => item.id === value.palette) ? (value.palette as Palette) : DEFAULTS.palette,
    chartStyle: CHART_STYLES.includes(value.chartStyle as ChartStyle)
      ? (value.chartStyle as ChartStyle)
      : DEFAULTS.chartStyle,
    translucent: value.translucent === true,
    hudEnabled: value.hudEnabled === true,
    hudColor: typeof value.hudColor === "string" && /^#[0-9a-fA-F]{6}$/.test(value.hudColor) ? value.hudColor : "#080d14",
    hudMode: value.hudMode === "lowest" || value.hudMode === "cycle" ? value.hudMode : "all",
    hudHidden: Array.isArray(value.hudHidden) ? value.hudHidden.filter((id): id is string => typeof id === "string").slice(0, 200) : [],
    hudOpacity:
      typeof value.hudOpacity === "number" && Number.isFinite(value.hudOpacity)
        ? Math.min(100, Math.max(30, Math.round(value.hudOpacity)))
        : 85,
    deviceColumns: value.deviceColumns === 1 ? 1 : 2,
    accent:
      typeof value.accent === "string" && /^#[0-9a-fA-F]{6}$/.test(value.accent)
        ? value.accent
        : DEFAULTS.accent,
    background: BACKGROUNDS.includes(value.background as Background)
      ? (value.background as Background)
      : DEFAULTS.background,
    notificationSound: value.notificationSound !== false,
    deviceReadOnly: value.deviceReadOnly === true,
    experimentalDevices: value.experimentalDevices === true,
    autoLearnDevices: value.autoLearnDevices !== false,
    autoUpdateCheck: value.autoUpdateCheck !== false,
    notifyFull: value.notifyFull !== false,
    notifyEighty: value.notifyEighty === true,
    chargeReminder: value.chargeReminder !== false,
    deviceThresholds: thresholds(value.deviceThresholds),
    soundSystemFull: fileName(value.soundSystemFull),
    soundSystemLow: fileName(value.soundSystemLow),
    gameMode: value.gameMode !== false,
    globalShortcut:
      typeof value.globalShortcut === "string" && value.globalShortcut.length <= 40
        ? value.globalShortcut
        : DEFAULTS.globalShortcut,
    apiEnabled: value.apiEnabled === true,
    apiPort:
      typeof value.apiPort === "number" && Number.isInteger(value.apiPort) && value.apiPort >= 1024 && value.apiPort <= 65535
        ? value.apiPort
        : DEFAULTS.apiPort,
    pushChannel: value.pushChannel === "ntfy" || value.pushChannel === "pushover" ? value.pushChannel : "off",
    ntfyServer:
      typeof value.ntfyServer === "string" && /^https?:\/\/\S+$/.test(value.ntfyServer) && value.ntfyServer.length <= 200
        ? value.ntfyServer
        : DEFAULTS.ntfyServer,
    pushLow: value.pushLow !== false,
    pushFull: value.pushFull === true,
    pushReminder: value.pushReminder !== false,
    audioSwitch: value.audioSwitch === true,
    audioOverrides: stringMap(value.audioOverrides),
    audioFallback: audioFallback(value.audioFallback),
    gameProfiles: sanitizeGameProfiles(value.gameProfiles),
    pinnedDevices: sanitizePinned(value.pinnedDevices),
    deviceOrder: sanitizePinned(value.deviceOrder),
    hiddenDevices: stringMap(value.hiddenDevices),
    mutedDevices: Array.isArray(value.mutedDevices)
      ? value.mutedDevices.filter((key: unknown): key is string => typeof key === "string" && key.length > 0).slice(0, 256)
      : [],
    deviceSounds: stringMap(value.deviceSounds),
    quietFrom: minuteOfDay(value.quietFrom),
    quietTo: minuteOfDay(value.quietTo),
    mqttHost: typeof value.mqttHost === "string" ? value.mqttHost.trim().slice(0, 253) : "",
    mqttPort: typeof value.mqttPort === "number" && Number.isInteger(value.mqttPort) && value.mqttPort >= 0 && value.mqttPort <= 65535 ? value.mqttPort : 0,
    mqttTls: value.mqttTls === true,
    mqttUser: typeof value.mqttUser === "string" ? value.mqttUser.slice(0, 128) : "",
    offline: value.offline === true,
    trayIcons: value.trayIcons === "pinned" || value.trayIcons === "all" ? value.trayIcons : "single",
    trayKeepOffline: value.trayKeepOffline === true,
    webhookTrigger: value.webhookTrigger === "eighty" || value.webhookTrigger === "full" ? value.webhookTrigger : "off",
    webhookEvents: Array.isArray(value.webhookEvents)
      ? WEBHOOK_EVENTS.filter((event) => (value.webhookEvents as unknown[]).includes(event))
      : value.webhookTrigger === "eighty" || value.webhookTrigger === "full"
        ? [value.webhookTrigger]
        : [],
    soundFileFull: fileName(value.soundFileFull),
    soundFileLow: fileName(value.soundFileLow),
    backgroundImage: dataUri(value.backgroundImage),
    devicesImage: dataUri(value.devicesImage),
  };
}

function readLocal(): Settings {
  try {
    const raw = localStorage.getItem(STORE_KEY);
    const loaded = sanitize(raw ? JSON.parse(raw) : null);
    // Up to 0.3.x the API token and webhook address were kept here in plain
    // text; the tray has moved them to Credential Manager, so drop the copy.
    if (raw && /"(apiToken|webhookUrl)"/.test(raw)) localStorage.setItem(STORE_KEY, JSON.stringify(loaded));
    const images = localStorage.getItem(IMAGES_KEY);
    return images ? { ...loaded, ...imagesOf(JSON.parse(images)) } : loaded;
  } catch {
    return DEFAULTS;
  }
}

function writeLocal(settings: Settings, images: boolean) {
  try {
    localStorage.setItem(STORE_KEY, JSON.stringify(withoutImages(settings)));
    if (images) localStorage.setItem(IMAGES_KEY, JSON.stringify(imagesOf(settings)));
  } catch {
    /* storage unavailable */
  }
}

/**
 * Only the dashboard reads and writes the settings store and tells the tray
 * process about them. The tray card reads the same settings from
 * localStorage (one origin, one copy) and is not allowed to call anything
 * else (capabilities/tray-card.json). The native HUD reads the store itself.
 */
const OWNER = typeof window === "undefined" || (window.location.hash !== "#tray" && window.location.hash !== "#update");

export function SettingsProvider({ children }: { children: ReactNode }) {
  const { t } = useTranslation();
  const [settings, setSettings] = useState<Settings>(readLocal);
  const [ready, setReady] = useState(false);
  const storeRef = useRef<StoreHandle | null>(null);
  const imageStoreRef = useRef<StoreHandle | null>(null);
  // Until the pictures are known to be in their own file, every save writes
  // them there too: the settings file no longer carries them.
  const imagesSaved = useRef(false);
  // `ready` is also true after a failed load; only a store that was read can be written back.
  const storeRead = useRef(false);
  // Why the store could not be used, when reading it did work.
  const moveFailure = useRef<string | null>(null);
  const settingsRef = useRef(settings);
  settingsRef.current = settings;

  useEffect(() => {
    let cancelled = false;

    (async () => {
      let loaded = readLocal();

      if (isTauri && OWNER) {
        try {
          const store: StoreHandle = openAppStore(STORE_FILE);
          storeRef.current = store;
          const imageStore: StoreHandle = openAppStore(IMAGES_FILE);
          imageStoreRef.current = imageStore;
          loaded = await loadStored(store, imageStore, loaded);
          writeLocal(loaded, true);
          imagesSaved.current = true;
          storeRead.current = true;
        } catch (err) {
          console.error("store load failed", err);
          if (err instanceof PicturesNotMoved) moveFailure.current = err.message;
        }

        try {
          const { isEnabled } = await import("@tauri-apps/plugin-autostart");
          loaded = { ...loaded, autostart: await isEnabled() };
        } catch {
          /* plugin unavailable */
        }
      }

      if (cancelled) return;
      setSettings(loaded);
      setReady(true);
    })();

    return () => {
      cancelled = true;
    };
  }, []);

  // The tray card reads settings from localStorage only, so it follows the
  // dashboard's writes as they land.
  useEffect(() => {
    if (OWNER) return;
    const onStorage = (event: StorageEvent) => {
      if (event.key === STORE_KEY) setSettings(readLocal());
    };
    window.addEventListener("storage", onStorage);
    return () => window.removeEventListener("storage", onStorage);
  }, []);

  // Keep i18next, the Rust poll loop and the tray menu in sync with settings.
  useEffect(() => {
    if (!ready) return;
    void loadLanguage(settings.locale);
    // Screen readers pick their voice from this.
    document.documentElement.lang = settings.locale;
    void setPollSeconds(settings.pollSeconds);
  }, [ready, settings.locale, settings.pollSeconds]);

  // The toasts come from Rust, so the switch has to reach it: the store is only
  // read at launch, and a setting that needs a restart is not a setting.
  useEffect(() => {
    if (!ready || !OWNER) return;
    void setNotificationSound(settings.notificationSound);
  }, [ready, settings.notificationSound]);

  useEffect(() => {
    if (!ready || !OWNER) return;
    void setDeviceReadOnly(settings.deviceReadOnly);
  }, [ready, settings.deviceReadOnly]);

  useEffect(() => {
    if (!ready || !OWNER) return;
    void setExperimentalDevices(settings.experimentalDevices);
  }, [ready, settings.experimentalDevices]);

  useEffect(() => {
    if (!ready || !OWNER) return;
    void setAutoUpdateCheck(settings.autoUpdateCheck);
  }, [ready, settings.autoUpdateCheck]);

  // The tray raises these toasts with the window closed, so every change is
  // handed to it at once (it also reads them from the store at launch).
  useEffect(() => {
    if (!ready || !OWNER) return;
    void setAlertSettings({
      notifyFull: settings.notifyFull,
      notifyEighty: settings.notifyEighty,
      chargeReminder: settings.chargeReminder,
      deviceThresholds: settings.deviceThresholds,
      soundSystemFull: settings.soundSystemFull,
      soundSystemLow: settings.soundSystemLow,
      gameMode: settings.gameMode,
      pushChannel: settings.pushChannel,
      ntfyServer: settings.ntfyServer,
      pushLow: settings.pushLow,
      pushFull: settings.pushFull,
      pushReminder: settings.pushReminder,
      hiddenDevices: settings.hiddenDevices,
      mutedDevices: settings.mutedDevices,
      deviceSounds: settings.deviceSounds,
      quietFrom: settings.quietFrom,
      quietTo: settings.quietTo,
      mqttHost: settings.mqttHost,
      mqttPort: settings.mqttPort,
      mqttTls: settings.mqttTls,
      mqttUser: settings.mqttUser,
      offline: settings.offline,
      trayIcons: settings.trayIcons,
      trayKeepOffline: settings.trayKeepOffline,
      pinnedDevices: settings.pinnedDevices,
      webhookTrigger: settings.webhookTrigger,
      webhookEvents: settings.webhookEvents,
    });
  }, [
    ready,
    settings.notifyFull,
    settings.notifyEighty,
    settings.chargeReminder,
    settings.deviceThresholds,
    settings.soundSystemFull,
    settings.soundSystemLow,
    settings.gameMode,
    settings.pushChannel,
    settings.ntfyServer,
    settings.pushLow,
    settings.pushFull,
    settings.pushReminder,
    settings.hiddenDevices,
    settings.mutedDevices,
    settings.deviceSounds,
    settings.quietFrom,
    settings.quietTo,
    settings.mqttHost,
    settings.mqttPort,
    settings.mqttTls,
    settings.mqttUser,
    settings.offline,
    settings.trayIcons,
    settings.trayKeepOffline,
    settings.pinnedDevices,
    settings.webhookTrigger,
    settings.webhookEvents,
  ]);

  useEffect(() => {
    if (!ready || !OWNER) return;
    void setAudioSettings({
      enabled: settings.audioSwitch,
      overrides: settings.audioOverrides,
      fallback: settings.audioFallback?.id ?? null,
    });
  }, [ready, settings.audioSwitch, settings.audioOverrides, settings.audioFallback]);

  useEffect(() => {
    if (!ready || !OWNER) return;
    void setGameProfiles(settings.gameProfiles);
  }, [ready, settings.gameProfiles]);

  // Only the dashboard drives the HUD; the tray card shares this provider
  // but must not open or close windows itself.
  useEffect(() => {
    if (!ready || window.location.hash) return;
    void setHud({ enabled: settings.hudEnabled, opacity: settings.hudOpacity, color: parseInt(settings.hudColor.slice(1), 16) });
  }, [ready, settings.hudEnabled, settings.hudOpacity, settings.hudColor]);

  // Painted before `ready` too, so the first frame is not the wrong theme.
  useEffect(() => {
    paint(settings);
  }, [settings]);

  // Only `system` cares what Windows is doing.
  useEffect(() => {
    if (settings.theme !== "system") return;
    const media = window.matchMedia(DARK_QUERY);
    const onChange = () => paint(settings);
    media.addEventListener("change", onChange);
    return () => media.removeEventListener("change", onChange);
  }, [settings]);

  useEffect(() => {
    if (!ready || !OWNER) return;
    void applyLocalization(settings.locale);
  }, [ready, settings.locale]);

  const update = useCallback(
    async (patch: Partial<Settings>) => {
      // From the latest settings, not this render's: a second change before the
      // next render, or after an await, would write the first one's old value.
      const next = sanitize({ ...settingsRef.current, ...patch });
      settingsRef.current = next;
      const images = savesPictures(patch, imagesSaved.current);
      setSettings(next);
      writeLocal(next, images);

      if (storeRef.current && storeRead.current) {
        try {
          await saveStored(storeRef.current, imageStoreRef.current, next, images);
          if (images && imageStoreRef.current) imagesSaved.current = true;
        } catch (err) {
          console.error("store save failed", err);
        }
      }

      if (isTauri && patch.autostart !== undefined) {
        try {
          const { enable, disable } = await import("@tauri-apps/plugin-autostart");
          await (patch.autostart ? enable() : disable());
        } catch (err) {
          console.error("autostart toggle failed", err);
        }
      }
    },
    [],
  );

  const flush = useCallback(async () => {
    if (!storeRead.current || !storeRef.current) throw new Error(moveFailure.current ?? t("backupStoreUnreadable"));
    await saveStored(storeRef.current, imageStoreRef.current, settingsRef.current, savesPictures({}, imagesSaved.current));
  }, [t]);

  const value = useMemo<SettingsContextValue>(
    () => ({ settings, ready, update, flush }),
    [settings, ready, update, flush],
  );

  return <SettingsContext.Provider value={value}>{children}</SettingsContext.Provider>;
}

export function useSettings() {
  const ctx = useContext(SettingsContext);
  if (!ctx) throw new Error("useSettings must be used inside SettingsProvider");
  return ctx;
}
