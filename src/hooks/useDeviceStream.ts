// Copyright (c) 2026 AxthrowA. All rights reserved.
import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { BatteryReading, DeviceSnapshot } from "../lib/bridge";
import {
  EVENT_BATTERY,
  EVENT_DEVICES,
  EVENT_OPEN_SETTINGS,
  isTauri,
  lastDevices,
  lastReading,
  onEvent,
} from "../lib/bridge";

// Bluetooth discovery is backgrounded; a foreground HID refresh should not
// leave the button disabled indefinitely if a receiver fails to answer.
const REFRESH_TIMEOUT_MS = 30000;
const AUTO_REFRESH_THROTTLE_MS = 3000;

/**
 * The tray process's readings as they arrive: the cached snapshot first, then
 * every event, never letting an older one replace a newer one. `refresh`
 * asks for a poll and stays busy until the snapshot that answers it lands.
 */
export function useDeviceStream(onOpenSettings: () => void) {
  const [reading, setReading] = useState<BatteryReading | null>(null);
  const [devices, setDevices] = useState<DeviceSnapshot | null>(null);
  const [refreshing, setRefreshing] = useState(isTauri);
  const [searching, setSearching] = useState(isTauri);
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
  const openSettingsRef = useRef(onOpenSettings);
  openSettingsRef.current = onOpenSettings;

  useEffect(() => {
    if (!import.meta.env.DEV || isTauri) return;
    if (!new URLSearchParams(window.location.search).has("preview")) return;
    let cancelled = false;
    void import("../lib/previewDevices").then((mod) => {
      if (!cancelled) setDevices(mod.previewDevices());
    });
    return () => {
      cancelled = true;
    };
  }, []);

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
        subscribe<void>(EVENT_OPEN_SETTINGS, () => openSettingsRef.current()),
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

  return { reading, devices, refreshing, searching, refresh };
}
