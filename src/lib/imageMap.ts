// Copyright (c) 2026 AxthrowA. All rights reserved.
import { useCallback, useEffect, useRef, useState } from "react";
import { isTauri, openAppStore } from "./bridge";
import type { AppStoreFile } from "./bridge";

/**
 * Pictures kept against device names.
 *
 * Two things need this — the small brand logo and the card's own backdrop —
 * and they need exactly the same handling: keyed by name so the picture
 * survives a reconnect and follows a rename, mirrored into localStorage so the
 * first frame after launch already has it, and written to a JSON store that is
 * only there under Tauri. Only the file and the key differ, so that is all the
 * caller passes.
 */
export type ImageMap = Record<string, string>;

type StoreHandle = {
  get: <T>(key: string) => Promise<T | undefined>;
  set: (key: string, value: unknown) => Promise<void>;
  save: () => Promise<void>;
};

/** Names arrive spelled differently by different readers; this is the key. */
export function imageKey(name: string): string {
  return name.toLowerCase().replace(/[^a-z0-9]/g, "");
}

function readLocal(storeKey: string): ImageMap {
  try {
    const raw = localStorage.getItem(storeKey);
    return raw ? (JSON.parse(raw) as ImageMap) : {};
  } catch {
    return {};
  }
}

function writeLocal(storeKey: string, map: ImageMap) {
  try {
    localStorage.setItem(storeKey, JSON.stringify(map));
  } catch {
    /* storage unavailable */
  }
}

export function useImageMap(storeFile: AppStoreFile, storeKey: string) {
  const [map, setMap] = useState<ImageMap>({});
  const [ready, setReady] = useState(false);
  const mapRef = useRef<ImageMap>({});
  const storeRef = useRef<StoreHandle | null>(null);
  const saveQueue = useRef(Promise.resolve());

  useEffect(() => {
    let cancelled = false;

    (async () => {
      let loaded = readLocal(storeKey);
      if (isTauri) {
        try {
          const store: StoreHandle = openAppStore(storeFile);
          storeRef.current = store;
          const stored = await store.get<ImageMap>(storeKey);
          if (stored) loaded = stored;
        } catch (err) {
          console.error(`${storeFile} load failed`, err);
        }
      }
      if (!cancelled) {
        mapRef.current = loaded;
        setMap(loaded);
        setReady(true);
      }
    })();

    return () => {
      cancelled = true;
    };
  }, [storeFile, storeKey]);

  const persist = useCallback(
    async (next: ImageMap) => {
      mapRef.current = next;
      setMap(next);
      writeLocal(storeKey, next);
      const run = saveQueue.current.then(async () => {
        const store = storeRef.current;
        if (!store) return;
        try {
          await store.set(storeKey, mapRef.current);
          await store.save();
        } catch (err) {
          console.error(`${storeFile} save failed`, err);
        }
      });
      saveQueue.current = run.then(
        () => undefined,
        () => undefined,
      );
      await run;
    },
    [storeFile, storeKey],
  );

  const setImage = useCallback(
    async (name: string, dataUri: string) => {
      await persist({ ...mapRef.current, [imageKey(name)]: dataUri });
    },
    [persist],
  );

  /** Leave a picture the user already chose where it is. */
  const setImageIfAbsent = useCallback(
    async (name: string, dataUri: string) => {
      const key = imageKey(name);
      if (mapRef.current[key]) return false;
      await persist({ ...mapRef.current, [key]: dataUri });
      return true;
    },
    [persist],
  );

  const clearImage = useCallback(
    async (name: string) => {
      const next = { ...mapRef.current };
      delete next[imageKey(name)];
      await persist(next);
    },
    [persist],
  );

  /** Keep the picture attached when a device is renamed. */
  const moveImage = useCallback(
    async (fromName: string, toName: string) => {
      const from = imageKey(fromName);
      const to = imageKey(toName);
      if (from === to || !mapRef.current[from]) return;
      const next = { ...mapRef.current, [to]: mapRef.current[from] };
      delete next[from];
      await persist(next);
    },
    [persist],
  );

  const imageFor = useCallback((name: string) => map[imageKey(name)], [map]);

  return { map, ready, imageFor, setImage, setImageIfAbsent, clearImage, moveImage };
}
