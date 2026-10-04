// Copyright (c) 2026 AxthrowA. All rights reserved.
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import packageInfo from "../package.json";
import appIcon from "../src-tauri/icons/128x128.png";
import { AddDeviceModal } from "./components/AddDeviceModal";
import { brandHasMark } from "./components/BrandLogo";
import { ChargeStatsModal } from "./components/ChargeStatsModal";
import { MouseSettingsModal } from "./components/MouseSettingsModal";
import { PollingTestModal } from "./components/PollingTestModal";
import { DeviceCard } from "./components/DeviceCard";
import { SettingsModal } from "./components/SettingsModal";
import { useSettings } from "./context/SettingsContext";
import type { BatteryReading, DeviceReading, DeviceSnapshot } from "./lib/bridge";
import { ImageCropModal } from "./components/ImageCropModal";
import { loadRemembered, saveRemembered, withRemembered } from "./lib/rememberedCards";
import {
  BACKGROUND_TARGET,
  CARD_TARGET,
  DEVICES_TARGET,
  pickImageFile,
  targetFrom,
  useCardImages,
} from "./lib/images";
import type { ImageTarget } from "./lib/images";
import {
  clearImageLookup,
  imageAttemptId,
  imageLookupBusy,
  imageMissed,
  lookupBrandLogo,
  adoptLegacyAutoImage,
  autoImage,
  autoImageStale,
  forgetAutoImage,
  lookupDeviceColours,
  lookupDeviceImage,
  markAutoImage,
  markImageLookup,
  rememberImageMiss,
  type DeviceColour,
} from "./lib/deviceImage";
import { pickLogoFile, useLogos } from "./lib/logos";
import { deviceIdentity } from "./lib/identity";
import {
  EVENT_BATTERY,
  EVENT_DEVICES,
  EVENT_OPEN_SETTINGS,
  closeToTray,
  isTauri,
  lastDevices,
  lastReading,
  onEvent,
} from "./lib/bridge";

// Bluetooth discovery is backgrounded; a foreground HID refresh should not
// leave the button disabled indefinitely if a receiver fails to answer.
const REFRESH_TIMEOUT_MS = 30000;
const AUTO_REFRESH_THROTTLE_MS = 3000;

function GaugeIcon() {
  return (
    <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" aria-hidden="true">
      <path d="M4.5 17a8.5 8.5 0 1 1 15 0" />
      <path d="m12 13 4-4.5" />
      <circle cx="12" cy="13" r="1.4" fill="currentColor" stroke="none" />
    </svg>
  );
}

function GearIcon() {
  return (
    <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8">
      <circle cx="12" cy="12" r="3.2" />
      <path
        strokeLinecap="round"
        d="M19.4 15a1.7 1.7 0 0 0 .3 1.9l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.9-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.9.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.9 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.9l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.9.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.9-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.9V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z"
      />
    </svg>
  );
}

// A connected device still deserves a card when Windows can identify it but
// its battery protocol does not answer. `online` intentionally remains a
// smaller, battery-reading-oriented view used by the tray/backend.
function visibleDevices(snapshot: DeviceSnapshot | null): DeviceReading[] {
  return snapshot?.devices.filter((device) => device.ok || device.present) ?? [];
}

function RefreshIcon({ active }: { active: boolean }) {
  return (
    <svg className={active ? "refresh-icon is-spinning" : "refresh-icon"} width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <path d="M20 11a8 8 0 1 0-2.2 6.8" />
      <path d="M20 4v7h-7" />
    </svg>
  );
}

function artworkKey(device: DeviceReading): string {
  return deviceIdentity(device);
}

type ChargeMemory = Pick<
  DeviceReading,
  | "fullChargedAtMs"
  | "batteryRuntimeMs"
  | "previousBatteryRuntimeMs"
  | "consumedPercent"
  | "previousConsumedPercent"
  | "batteryRuntimeComplete"
>;

/** A poll that has not attached history yet must not blank the numbers already shown. */
function rememberCharge(device: DeviceReading, memory: Map<string, ChargeMemory>): DeviceReading {
  const id = deviceIdentity(device);
  if (device.fullChargedAtMs != null) {
    memory.set(id, {
      fullChargedAtMs: device.fullChargedAtMs,
      batteryRuntimeMs: device.batteryRuntimeMs,
      previousBatteryRuntimeMs: device.previousBatteryRuntimeMs,
      consumedPercent: device.consumedPercent,
      previousConsumedPercent: device.previousConsumedPercent,
      batteryRuntimeComplete: device.batteryRuntimeComplete,
    });
    return device;
  }
  const saved = memory.get(id);
  return saved ? { ...device, ...saved } : device;
}

export default function App() {
  const { t } = useTranslation();
  const { settings, ready } = useSettings();
  const { logosReady, logoFor, setLogo, setLogoIfAbsent, clearLogo, moveLogo } = useLogos();
  const {
    cardImagesReady,
    cardImageFor,
    setCardImage,
    setCardImageIfAbsent,
    clearCardImage,
    moveCardImage,
  } = useCardImages();
  const [reading, setReading] = useState<BatteryReading | null>(null);
  const [devices, setDevices] = useState<DeviceSnapshot | null>(null);
  const [statsId, setStatsId] = useState<string | null>(null);
  const [mouseTarget, setMouseTarget] = useState<string | null>(null);
  const [statsHold, setStatsHold] = useState<DeviceReading | null>(null);
  const [refreshing, setRefreshing] = useState(isTauri);
  const [searching, setSearching] = useState(isTauri);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [pollingOpen, setPollingOpen] = useState(false);
  const [addOpen, setAddOpen] = useState(false);
  const [cropping, setCropping] = useState<{
    file: File;
    target: ImageTarget;
    resolve: (uri: string | null) => void;
  } | null>(null);
  const timeoutRef = useRef<number | null>(null);
  const refreshPendingRef = useRef<{
    id: number;
    startedAtMs: number;
    previousDevicesAtMs: number;
  } | null>(null);
  const refreshIdRef = useRef(0);
  const lastAutoRefreshAtRef = useRef(0);
  const listenersReadyRef = useRef(false);
  const latestReadingAtRef = useRef(0);
  const latestDevicesAtRef = useRef(0);
  const devicesFrame = useRef<HTMLElement>(null);
  const chargeMemory = useRef(new Map<string, ChargeMemory>());
  const remembered = useRef(loadRemembered());
  const [rememberedVersion, setRememberedVersion] = useState(0);

  // Saves are spaced out while polling; write the latest "last seen" times
  // when the window goes away.
  useEffect(() => {
    const flush = () => saveRemembered(remembered.current);
    window.addEventListener("pagehide", flush);
    return () => window.removeEventListener("pagehide", flush);
  }, []);

  useEffect(() => {
    if (!import.meta.env.DEV || isTauri) return;
    if (!new URLSearchParams(window.location.search).has("preview")) return;
    let cancelled = false;
    void import("./lib/previewDevices").then((mod) => {
      if (!cancelled) setDevices(mod.previewDevices());
    });
    return () => {
      cancelled = true;
    };
  }, []);

  // The colours each model comes in, asked once per card.
  const [colours, setColours] = useState<Record<string, DeviceColour[]>>({});
  const askedColours = useRef(new Set<string>());
  useEffect(() => {
    if (!isTauri && !import.meta.env.DEV) return;
    for (const device of visibleDevices(devices)) {
      const key = deviceIdentity(device);
      const model = (device.model || device.product).trim();
      if (!key || model.length < 3 || askedColours.current.has(key)) continue;
      askedColours.current.add(key);
      void lookupDeviceColours(device.brandLabel, model).then((found) => {
        if (found.length > 1) setColours((known) => ({ ...known, [key]: found }));
      });
    }
  }, [devices]);

  useEffect(() => {
    if (!cardImagesReady || !isTauri) return;
    const list = visibleDevices(devices);
    let cancelled = false;
    void (async () => {
      for (const device of list) {
        if (cancelled) return;
        const model = (device.model || device.product).trim();
        const attempt = imageAttemptId(device.brandLabel, model);
        const key = artworkKey(device);
        if (model.length < 3) continue;
        const existing = cardImageFor(key);
        if (existing) await adoptLegacyAutoImage(key, existing);
        if (cancelled) return;
        // A picture the app chose under an older version is chosen again: the
        // product database may have a better one now. The user's own stays.
        const stale = !!cardImageFor(key) && autoImageStale(key);
        if (cardImageFor(key) && !stale) continue;
        if (imageMissed(attempt) || imageLookupBusy(attempt)) continue;
        markImageLookup(attempt);
        const colour = stale ? autoImage(key)?.colour : undefined;
        const uri = colour
          ? (await lookupDeviceColours(device.brandLabel, model)).find((c) => c.name === colour)?.image ??
            (await lookupDeviceImage(device.brandLabel, model))
          : await lookupDeviceImage(device.brandLabel, model);
        clearImageLookup(attempt);
        if (uri === undefined) continue;
        if (!uri) {
          rememberImageMiss(attempt);
          continue;
        }
        if (cancelled) return;
        if (stale) await setCardImage(key, uri);
        else await setCardImageIfAbsent(key, uri);
        markAutoImage(key, colour);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [devices, cardImagesReady, cardImageFor, setCardImage, setCardImageIfAbsent]);

  useEffect(() => {
    if (!logosReady || !isTauri) return;
    const list = visibleDevices(devices);
    let cancelled = false;
    void (async () => {
      for (const device of list) {
        if (cancelled) return;
        const brand = device.brandLabel.trim();
        if (brand.length < 2 || brandHasMark(device.brand)) continue;
        const attempt = imageAttemptId("logo", brand);
        if (logoFor(brand) || imageMissed(attempt) || imageLookupBusy(attempt)) continue;
        markImageLookup(attempt);
        const uri = await lookupBrandLogo(brand);
        clearImageLookup(attempt);
        if (uri === undefined) continue;
        if (!uri) {
          rememberImageMiss(attempt);
          continue;
        }
        if (!cancelled) await setLogoIfAbsent(brand, uri);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [devices, logosReady, logoFor, setLogoIfAbsent]);

  useEffect(() => {
    if (!cardImagesReady || !logosReady) return;
    for (const device of visibleDevices(devices)) {
      const stable = deviceIdentity(device);
      const legacy = device.deviceId.trim();
      if (!legacy || legacy === stable) continue;
      if (!cardImageFor(stable) && cardImageFor(legacy)) void moveCardImage(legacy, stable);
      if (!logoFor(stable) && logoFor(legacy)) void moveLogo(legacy, stable);
    }
  }, [devices, cardImagesReady, logosReady, cardImageFor, logoFor, moveCardImage, moveLogo]);

  useEffect(() => {
    if (!statsId) return;
    const live = visibleDevices(devices).find((device) => deviceIdentity(device) === statsId);
    if (live) setStatsHold(rememberCharge(live, chargeMemory.current));
  }, [devices, statsId]);

  const finishRefresh = useCallback(() => {
    refreshPendingRef.current = null;
    setRefreshing(false);
    setSearching(false);
    if (timeoutRef.current) {
      window.clearTimeout(timeoutRef.current);
      timeoutRef.current = null;
    }
  }, []);

  const applyReading = useCallback((value: BatteryReading | null) => {
    if (!value || value.updatedAtMs < latestReadingAtRef.current) return;
    latestReadingAtRef.current = value.updatedAtMs;
    setReading(value);
    // A battery event can belong to a scan already in flight when Refresh was
    // clicked. Only the corresponding devices snapshot completes a refresh.
  }, []);

  const applyDevices = useCallback(
    (value: DeviceSnapshot | null, live = true) => {
      if (!value || value.updatedAtMs < latestDevicesAtRef.current) return;
      latestDevicesAtRef.current = value.updatedAtMs;
      setDevices(value);
      applyReading(value.primary);
      if (live) {
        const pending = refreshPendingRef.current;
        if (
          !pending ||
          (value.updatedAtMs >= pending.startedAtMs &&
            value.updatedAtMs > pending.previousDevicesAtMs)
        ) {
          finishRefresh();
        }
      }
    },
    [applyReading, finishRefresh],
  );

  const refresh = useCallback(async (automatic = false) => {
    if (!isTauri || refreshPendingRef.current) return;
    const now = Date.now();
    if (automatic) {
      if (now - lastAutoRefreshAtRef.current < AUTO_REFRESH_THROTTLE_MS) return;
      lastAutoRefreshAtRef.current = now;
    }
    const id = ++refreshIdRef.current;
    refreshPendingRef.current = {
      id,
      startedAtMs: now,
      previousDevicesAtMs: latestDevicesAtRef.current,
    };
    setRefreshing(true);
    setSearching(true);
    if (timeoutRef.current) window.clearTimeout(timeoutRef.current);
    timeoutRef.current = window.setTimeout(() => {
      if (refreshPendingRef.current?.id === id) finishRefresh();
    }, REFRESH_TIMEOUT_MS);
    try {
      // Use a rejecting invoke here: the bridge's safeInvoke deliberately
      // swallows command errors, which would leave this button spinning.
      await invoke<void>("refresh_now");
    } catch (error) {
      console.error("invoke refresh_now failed", error);
      if (refreshPendingRef.current?.id === id) finishRefresh();
    }
  }, [finishRefresh]);

  useEffect(() => {
    const unlisteners: Array<() => void> = [];
    let cancelled = false;

    const subscribe = async <T,>(name: string, handler: (value: T) => void) => {
      try {
        const unlisten = await onEvent<T>(name, handler);
        // StrictMode can tear down this effect before listen() resolves.
        if (cancelled) unlisten();
        else unlisteners.push(unlisten);
      } catch (error) {
        console.error(`listen ${name} failed`, error);
      }
    };

    (async () => {
      // Listen first: the initial poll may finish while cached data is loading.
      await Promise.all([
        subscribe<BatteryReading>(EVENT_BATTERY, applyReading),
        subscribe<DeviceSnapshot>(EVENT_DEVICES, applyDevices),
        subscribe<void>(EVENT_OPEN_SETTINGS, () => setSettingsOpen(true)),
      ]);
      if (cancelled) return;
      listenersReadyRef.current = true;

      const [cached, cachedDevices] = await Promise.all([lastReading(), lastDevices()]);
      if (cancelled) return;
      // Timestamps keep a slow cached response from replacing a newer event.
      if (cachedDevices) applyDevices(cachedDevices, false);
      else applyReading(cached ?? null);
      if (isTauri) void refresh(true);
    })();

    return () => {
      cancelled = true;
      listenersReadyRef.current = false;
      unlisteners.forEach((fn) => fn());
      if (timeoutRef.current) window.clearTimeout(timeoutRef.current);
      timeoutRef.current = null;
      refreshPendingRef.current = null;
      lastAutoRefreshAtRef.current = 0;
    };
  }, [applyDevices, applyReading, refresh]);

  useEffect(() => {
    const onFocus = () => {
      if (!listenersReadyRef.current || !isTauri) return;
      void (async () => {
        const snap = await lastDevices();
        if (!listenersReadyRef.current) return;
        if (snap) applyDevices(snap, false);
        else {
          const cached = await lastReading();
          if (!listenersReadyRef.current) return;
          applyReading(cached);
        }
        if (listenersReadyRef.current) void refresh(true);
      })();
    };

    window.addEventListener("focus", onFocus);
    return () => window.removeEventListener("focus", onFocus);
  }, [applyDevices, applyReading, refresh]);

  const pickLogo = useCallback(
    async (name: string) => {
      const logo = await pickLogoFile();
      if (logo) await setLogo(name, logo);
    },
    [setLogo],
  );

  // Pick, then place: every frame in the app goes through the same two steps,
  // so the dialog lives here once and hands the result back to whoever asked.
  const requestImage = useCallback(
    async (frame: HTMLElement | null, fallback: ImageTarget) => {
      const file = await pickImageFile();
      if (!file) return null;
      const target = targetFrom(frame, fallback);
      return new Promise<string | null>((resolve) => setCropping({ file, target, resolve }));
    },
    [],
  );

  // The settings panel names the frame; only this side knows where it is.
  const requestPanelImage = useCallback(
    (which: "background" | "devices") =>
      which === "background"
        ? requestImage(document.documentElement, BACKGROUND_TARGET)
        : requestImage(devicesFrame.current, DEVICES_TARGET),
    [requestImage],
  );

  const pickCardImage = useCallback(
    async (name: string, frame: HTMLElement | null) => {
      const picture = await requestImage(frame, CARD_TARGET);
      if (picture) {
        await setCardImage(name, picture);
        forgetAutoImage(name);
      }
    },
    [requestImage, setCardImage],
  );

  // A rename has to carry both pictures, or the card loses its backdrop the
  // moment someone corrects the name the receiver reported.
  const renameArtwork = useCallback(
    async (from: string, to: string) => {
      await moveLogo(from, to);
      await moveCardImage(from, to);
    },
    [moveLogo, moveCardImage],
  );

  const cards = useMemo(
    () => withRemembered(visibleDevices(devices), remembered.current),
    [devices, rememberedVersion],
  );
  const forgetCard = useCallback((id: string) => {
    if (remembered.current.delete(id)) {
      saveRemembered(remembered.current);
      setRememberedVersion((version) => version + 1);
    }
  }, []);
  const onlineCount = cards.filter((device) => device.ok).length;
  const lowCount = cards.filter(
    (device) => device.ok && device.percent !== null && device.percent <= 20,
  ).length;
  const chargingCount = cards.filter((device) => device.ok && device.charging && !device.full).length;

  return (
    <div className="app-shell">
      <header className="app-header">
        <div className="app-brand">
          <span className="app-mark" aria-hidden="true">
            <img src={appIcon} alt="" width={43} height={43} draggable={false} />
          </span>
          <div className="app-brand-copy">
            <p className="app-eyebrow">{t("brandKicker")}</p>
            <h1 className="app-title">{t("appName")}</h1>
          </div>
        </div>
        <div className="app-header-actions">
          <button
            type="button"
            onClick={() => setPollingOpen(true)}
            className="icon-button"
            aria-label={t("pollingTest")}
            title={t("pollingTest")}
          >
            <GaugeIcon />
          </button>
          <button
            type="button"
            onClick={() => setSettingsOpen(true)}
            className="icon-button settings-trigger"
            aria-label={t("settings")}
            title={t("settings")}
          >
            <GearIcon />
          </button>
        </div>
      </header>

      <section className="hero-panel" aria-label={t("overview")}>
        <div className="hero-topline">
          <div>
            <p className="section-kicker">{t("overview")}</p>
            <h2 className="hero-title">{t("heroTitle")}</h2>
            <p className="hero-description">{t("heroDescription")}</p>
          </div>
          <span className={`live-pill${searching ? " is-busy" : ""}`} role="status">
            <span className="live-dot" />
            {searching ? t("refreshing") : `${onlineCount} ${t("online").toLowerCase()}`}
          </span>
        </div>
        <div className="overview">
          <div className="overview-stat">
            <span className="overview-value">{onlineCount}</span>
            <span className="overview-label">{t("connectedDevices")}</span>
          </div>
          <div className="overview-stat">
            <span className="overview-value">{lowCount}</span>
            <span className="overview-label">{t("lowBatteryCount")}</span>
          </div>
          <div className="overview-stat">
            <span className="overview-value">{chargingCount}</span>
            <span className="overview-label">{t("chargingCount")}</span>
          </div>
        </div>
      </section>

      <section
        ref={devicesFrame}
        className={`devices-frame${settings.devicesImage ? " has-image" : ""}`}
        style={
          settings.devicesImage
            ? {
                // The veil is what keeps the cards' own text legible over a
                // photograph; the picture is still plainly the picture.
                backgroundImage:
                  "linear-gradient(180deg," +
                  " color-mix(in srgb, var(--bh-canvas-mid) 38%, transparent)," +
                  " color-mix(in srgb, var(--bh-canvas-mid) 66%, transparent))," +
                  `url(${settings.devicesImage})`,
                backgroundSize: "cover",
                backgroundPosition: "center",
              }
            : undefined
        }
      >
        <div className="devices-heading">
          <div>
            <p className="section-kicker">{t("dashboard")}</p>
            <h2>{t("devicesTitle")}</h2>
          </div>
          <span className="device-count" aria-label={`${cards.length} ${t("devicesTitle")}`}>{cards.length}</span>
        </div>

        <div className="device-grid" data-columns={settings.deviceColumns}>
          {cards.map((raw, index) => {
            const device = rememberCharge(raw, chargeMemory.current);
            const artwork = deviceIdentity(device);
            const legacyId = device.deviceId.trim();
            const legacyProduct = device.product.trim();
            const legacyKeys = [legacyId, legacyProduct].filter(
              (key, position, keys) => key && key !== artwork && keys.indexOf(key) === position,
            );
            const stableLogo = logoFor(artwork);
            const stableCardImage = cardImageFor(artwork);
            const legacyLogo = legacyKeys.map((key) => logoFor(key)).find(Boolean);
            const legacyCard = legacyKeys.map((key) => cardImageFor(key)).find(Boolean);
            const logo = stableLogo
              ?? legacyLogo
              ?? (!brandHasMark(device.brand) ? logoFor(device.brandLabel) : undefined);
            const cardImage = stableCardImage ?? legacyCard;
            const clearLogoKey = stableLogo ? artwork : legacyKeys.find((key) => logoFor(key)) ?? artwork;
            const clearImageKey = stableCardImage
              ? artwork
              : legacyKeys.find((key) => cardImageFor(key)) ?? artwork;
            return (
              <DeviceCard
                key={artwork || `${device.brand}-${index}`}
                device={device}
                index={index}
                chargingLabel={t("charging")}
                fullLabel={t("fullyCharged")}
                offlineLabel={t("offline")}
                onForget={!device.ok && !device.present ? () => forgetCard(artwork) : undefined}
                forgetLabel={t("forgetDevice")}
                detectedLabel={t("detected")}
                identifiedByHardwareLabel={t("identifiedByHardware")}
                identifiedByNameLabel={t("identifiedByName")}
                locale={settings.locale}
                logo={logo}
                onPickLogo={() => void pickLogo(artwork)}
                onClearLogo={() => void clearLogo(clearLogoKey)}
                pickLogoLabel={t("pickLogo")}
                clearLogoLabel={t("removeLogo")}
                unverifiedLabel={t("unverified")}
                unverifiedHint={t("unverifiedHint")}
                image={cardImage}
                onPickImage={(frame) => void pickCardImage(artwork, frame)}
                onClearImage={() => {
                  forgetAutoImage(clearImageKey);
                  void clearCardImage(clearImageKey);
                }}
                pickImageLabel={t("cardImage")}
                clearImageLabel={t("removeCardImage")}
                colours={colours[artwork]}
                onPickColour={(colour) => {
                  void setCardImage(artwork, colour.image);
                  markAutoImage(artwork, colour.name);
                }}
                colourLabel={t("cardColour")}
                batteryLevelLabel={t("batteryLevel")}
                updatedLabel={t("updatedAt")}
                lowBatteryLabel={t("lowBatteryCount")}
                healthyLabel={t("batteryNormal")}
                fullAtLabel={t("fullAt")}
                statsLabel={t("stats")}
                onOpenMouse={
                  device.ok && device.mouseConfig
                    ? () => setMouseTarget(device.mouseConfig?.target ?? null)
                    : undefined
                }
                mouseSettingsLabel={t("mouseSettings")}
                noBatteryLabel={t("noBattery")}
                onOpenStats={() => {
                  setStatsId(artwork);
                  setStatsHold(device);
                }}
              />
            );
          })}
        </div>

        {cards.length === 0 ? (
          <div className="empty-state" role="status">
            <span className="empty-icon" aria-hidden="true">
              <svg width="32" height="32" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
                <rect x="2" y="7" width="17" height="10" rx="2" />
                <path d="M21 10v4M6 12h3m4 0h2" />
              </svg>
            </span>
            <h3>{searching ? t("refreshing") : t("noDevices")}</h3>
            <p>{searching ? t("searchingHint") : t("noDevicesHint")}</p>
          </div>
        ) : null}

        {reading && !reading.ok && reading.error && cards.length === 0 ? (
          <p className="scan-error">
            {reading.error}
          </p>
        ) : null}
      </section>

      <footer className="app-bottom">
        <div className="action-row">
          <button
            type="button"
            onClick={() => void refresh()}
            disabled={refreshing || !ready}
            className="refresh-button"
          >
            <RefreshIcon active={refreshing} />
            {refreshing ? t("refreshing") : t("refreshNow")}
          </button>
          <button type="button" onClick={() => setAddOpen(true)} className="add-button">
            <span aria-hidden="true">＋</span>
            {t("addDevice")}
          </button>
        </div>

        <div className="app-footnote">
          <span className="app-credit">Created by AxthrowA</span>
          <span className="footnote-divider" aria-hidden="true">·</span>
          <span className="app-version">v{packageInfo.version}</span>
          <span className="footnote-divider" aria-hidden="true">·</span>
          <span>
            {t("minimizeHint")}
            {isTauri ? (
              <>
                {" "}
                <button
                  type="button"
                  onClick={() => void closeToTray()}
                  className="close-link"
                >
                  {t("close")}
                </button>
              </>
            ) : null}
          </span>
        </div>
      </footer>

      <PollingTestModal open={pollingOpen} onClose={() => setPollingOpen(false)} />
      <SettingsModal
        open={settingsOpen}
        onClose={() => setSettingsOpen(false)}
        requestImage={requestPanelImage}
      />

      {cropping ? (
        <ImageCropModal
          file={cropping.file}
          target={cropping.target}
          onDone={(uri) => {
            cropping.resolve(uri);
            setCropping(null);
          }}
        />
      ) : null}
      <AddDeviceModal
        open={addOpen}
        onClose={() => setAddOpen(false)}
        monitored={visibleDevices(devices)}
        logoFor={logoFor}
        onPickLogo={pickLogo}
        onClearLogo={clearLogo}
        onRenameLogo={renameArtwork}
      />
      <MouseSettingsModal
        device={
          mouseTarget
            ? visibleDevices(devices).find((device) => device.ok && device.mouseConfig?.target === mouseTarget) ?? null
            : null
        }
        onClose={() => setMouseTarget(null)}
      />
      <ChargeStatsModal
        device={
          statsId
            ? (() => {
                const live = visibleDevices(devices).find((device) => deviceIdentity(device) === statsId);
                return live ? rememberCharge(live, chargeMemory.current) : statsHold;
              })()
            : null
        }
        locale={settings.locale}
        onClose={() => {
          setStatsId(null);
          setStatsHold(null);
        }}
      />
    </div>
  );
}
