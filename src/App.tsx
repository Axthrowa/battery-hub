import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { AddDeviceModal } from "./components/AddDeviceModal";
import { DeviceCard } from "./components/DeviceCard";
import { SettingsModal } from "./components/SettingsModal";
import { useSettings } from "./context/SettingsContext";
import type { BatteryReading, DeviceReading, DeviceSnapshot } from "./lib/bridge";
import { ImageCropModal } from "./components/ImageCropModal";
import {
  BACKGROUND_TARGET,
  CARD_TARGET,
  DEVICES_TARGET,
  pickImageFile,
  targetFrom,
  useCardImages,
} from "./lib/images";
import type { ImageTarget } from "./lib/images";
import { pickLogoFile, useLogos } from "./lib/logos";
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

function artworkKey(device: DeviceReading): string {
  return device.deviceId || device.product.trim() || device.model.trim();
}

export default function App() {
  const { t } = useTranslation();
  const { settings, ready } = useSettings();
  const { logoFor, setLogo, clearLogo, moveLogo } = useLogos();
  const { cardImageFor, setCardImage, clearCardImage, moveCardImage } = useCardImages();
  const [reading, setReading] = useState<BatteryReading | null>(null);
  const [devices, setDevices] = useState<DeviceSnapshot | null>(null);
  const [refreshing, setRefreshing] = useState(isTauri);
  const [searching, setSearching] = useState(isTauri);
  const [settingsOpen, setSettingsOpen] = useState(false);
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
      if (picture) await setCardImage(name, picture);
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

  const cards = useMemo(() => visibleDevices(devices), [devices]);
  const onlineCount = cards.filter((device) => device.ok).length;
  const lowCount = cards.filter(
    (device) => device.ok && device.percent !== null && device.percent <= 20,
  ).length;
  const chargingCount = cards.filter((device) => device.ok && device.charging).length;

  return (
    <div className="app-shell flex h-full flex-col px-5 pt-5 pb-5">
      <header className="app-header mb-4 flex items-start justify-between gap-3">
        <div className="app-brand flex min-w-0 items-center gap-3">
          <span className="app-mark grid h-11 w-11 shrink-0 place-items-center rounded-xl border border-accent/30 bg-accent/10 text-accent" aria-hidden="true">
            <svg width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
              <rect x="2.5" y="6" width="18" height="12" rx="2.5" />
              <path d="M22 10v4M6.5 12h4l1.5-2.5L14 15l1.5-3h2" />
            </svg>
          </span>
          <div className="min-w-0">
            <p className="app-eyebrow text-[10px] font-semibold tracking-[0.22em] text-accent/80 uppercase">
              Hardware Center
            </p>
            <h1 className="app-title mt-0.5 text-xl leading-tight font-semibold text-neutral-50">{t("appName")}</h1>
            <p className="app-subtitle mt-0.5 text-xs text-neutral-500">{t("subtitle")}</p>
          </div>
        </div>
        <button
          type="button"
          onClick={() => setSettingsOpen(true)}
          className="settings-trigger grid h-9 w-9 shrink-0 place-items-center rounded-xl border border-white/10 bg-ink-850 text-neutral-400 transition hover:border-accent/40 hover:text-accent"
          aria-label={t("settings")}
          title={t("settings")}
        >
          <GearIcon />
        </button>
      </header>

      <section className="overview mb-4 grid shrink-0 grid-cols-3 gap-2" aria-label={t("overview")}>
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
      </section>

      <section
        ref={devicesFrame}
        className={`devices-frame min-h-0 flex-1 overflow-y-auto ${
          settings.devicesImage ? "rounded-2xl p-2.5" : "pr-0.5"
        }`}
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
        <div className="mb-2 flex items-center justify-between">
          <h2 className="text-xs font-medium tracking-wide text-neutral-400 uppercase">
            {t("dashboard")}
          </h2>
        </div>

        <div className="device-grid grid grid-cols-1 gap-2.5 sm:grid-cols-2">
          {cards.map((device, index) => {
            const artwork = artworkKey(device);
            const legacyArtwork = device.product.trim();
            const legacyFallback = legacyArtwork && legacyArtwork !== artwork ? legacyArtwork : null;
            const stableLogo = logoFor(artwork);
            const stableCardImage = cardImageFor(artwork);
            const logo = stableLogo ?? (legacyFallback ? logoFor(legacyFallback) : undefined);
            const cardImage = stableCardImage ??
              (legacyFallback ? cardImageFor(legacyFallback) : undefined);
            return (
              <DeviceCard
                key={device.deviceId || `${device.brand}-${device.product}-${index}`}
                device={device}
                index={index}
                chargingLabel={t("charging")}
                fullLabel={t("fullyCharged")}
                offlineLabel={t("offline")}
                  detectedLabel={t("detected")}
                  identifiedByHardwareLabel={t("identifiedByHardware")}
                  identifiedByNameLabel={t("identifiedByName")}
                locale={settings.locale}
                logo={logo}
                onPickLogo={() => void pickLogo(artwork)}
                onClearLogo={() =>
                  void clearLogo(stableLogo || !legacyFallback ? artwork : legacyFallback)
                }
                pickLogoLabel={t("pickLogo")}
                clearLogoLabel={t("removeLogo")}
                unverifiedLabel={t("unverified")}
                unverifiedHint={t("unverifiedHint")}
                image={cardImage}
                onPickImage={(frame) => void pickCardImage(artwork, frame)}
                onClearImage={() =>
                  void clearCardImage(
                    stableCardImage || !legacyFallback ? artwork : legacyFallback,
                  )
                }
                pickImageLabel={t("cardImage")}
                clearImageLabel={t("removeCardImage")}
              />
            );
          })}
        </div>

        {cards.length === 0 ? (
          <p className="mt-4 rounded-xl border border-white/8 bg-ink-850/50 px-3 py-3 text-center text-xs text-neutral-500">
            {searching ? t("refreshing") : t("noDevices")}
            {!searching ? (
              <span className="mt-1 block text-neutral-600">{t("noDevicesHint")}</span>
            ) : null}
          </p>
        ) : null}

        <button
          type="button"
          onClick={() => setAddOpen(true)}
          className="mt-3 w-full rounded-xl border border-dashed border-white/15 py-2.5 text-xs font-medium text-neutral-400 transition hover:border-accent/40 hover:text-accent"
        >
          + {t("addDevice")}
        </button>

        {reading && !reading.ok && reading.error && cards.length === 0 ? (
          <p className="mt-3 rounded-xl border border-red-500/20 bg-red-500/10 px-3 py-2 text-xs text-red-300">
            {reading.error}
          </p>
        ) : null}
      </section>

      <div className="mt-4 shrink-0">
        <button
          type="button"
          onClick={() => void refresh()}
          disabled={refreshing || !ready}
          className="refresh-button w-full rounded-xl bg-accent py-3 text-sm font-semibold text-ink-950 transition hover:brightness-110 disabled:cursor-not-allowed disabled:opacity-50"
        >
          {refreshing ? t("refreshing") : t("refreshNow")}
        </button>

        <p className="mt-2.5 text-center text-[11px] text-neutral-600">
          {t("minimizeHint")}
          {isTauri ? (
            <>
              {" · "}
              <button
                type="button"
                onClick={() => void closeToTray()}
                className="underline decoration-dotted transition hover:text-neutral-400"
              >
                {t("close")}
              </button>
            </>
          ) : null}
        </p>
        <p className="mt-2 text-center text-[11px] font-medium tracking-wide text-neutral-500">
          Created by AxthrowA
        </p>
      </div>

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
        logoFor={logoFor}
        onPickLogo={pickLogo}
        onClearLogo={clearLogo}
        onRenameLogo={renameArtwork}
      />
    </div>
  );
}
