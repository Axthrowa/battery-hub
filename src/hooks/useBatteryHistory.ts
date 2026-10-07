// Copyright (c) 2026 AxthrowA. All rights reserved.
import { useEffect, useState } from "react";
import { batteryHistory, isTauri } from "../lib/bridge";
import type { HistorySample } from "../lib/history";

/** The tray stores a reading every quarter-hour at most; asking more often adds nothing. */
const REFRESH_MS = 5 * 60_000;

async function load(key: string, days: number): Promise<HistorySample[] | null> {
  if (isTauri) return batteryHistory(key, days);
  if (!import.meta.env.DEV) return null;
  const { previewHistory } = await import("../lib/previewDevices");
  return previewHistory(key, days);
}

/**
 * The battery history of each key over the last `days` days, refreshed every
 * few minutes while the window is open. Keys that leave the list are dropped.
 */
export function useBatteryHistory(keys: string[], days: number): Record<string, HistorySample[]> {
  const [history, setHistory] = useState<Record<string, HistorySample[]>>({});
  const joined = [...new Set(keys)].sort().join("\n");

  useEffect(() => {
    const wanted = joined ? joined.split("\n") : [];
    let cancelled = false;
    const fetchAll = async () => {
      const entries = await Promise.all(wanted.map(async (key) => [key, await load(key, days)] as const));
      if (cancelled) return;
      setHistory(Object.fromEntries(entries.filter((entry): entry is readonly [string, HistorySample[]] => !!entry[1])));
    };
    void fetchAll();
    const timer = window.setInterval(() => void fetchAll(), REFRESH_MS);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, [joined, days]);

  return history;
}
