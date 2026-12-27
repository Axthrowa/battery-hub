// Copyright (c) 2026 AxthrowA. All rights reserved.
import { useCallback, useEffect, useRef, useState } from "react";
import { isTauri, openAppStore } from "./bridge";
import type { AppStoreFile } from "./bridge";

/**
 * Pictures kept against device names.
 *
 * Two things need this — the small brand logo and the card's own backdrop —
 * and they need exactly the same handling: keyed by name so the picture
 * survives a reconnect and follows a rename, and written to a JSON store that
 * is only there under Tauri. A copy goes into localStorage for the tray card,
 * which may not open the store (capabilities/tray-card.json). Only the file and
 * the key differ, so that is all the caller passes.
 */
type ImageMap = Record<string, string>;

type StoreHandle = {
  get: <T>(key: string) => Promise<T | undefined>;
  set: (key: string, value: unknown) => Promise<void>;
  save: () => Promise<void>;
};

/** Names arrive spelled differently by different readers; this is the key. */
export function imageKey(name: string): string {
  return name.toLowerCase().replace(/[^\p{Alphabetic}\p{N}]/gu, "");
}

/** The key up to 0.7.0, the same for names that differ only in letters outside a-z. */
function oldImageKey(name: string): string {
  return name.toLowerCase().replace(/[^a-z0-9]/g, "");
}

/** The picture kept for a name, under the old key as long as there is no newer one. */
function pictureOf(map: ImageMap, name: string): string | undefined {
  return map[imageKey(name)] ?? map[oldImageKey(name)];
}

function without(map: ImageMap, name: string): ImageMap {
  const next = { ...map };
  delete next[imageKey(name)];
  delete next[oldImageKey(name)];
  return next;
}

function readLocal(storeKey: string): ImageMap {
  try {
    const raw = localStorage.getItem(storeKey);
    return raw ? (JSON.parse(raw) as ImageMap) : {};
  } catch {
    return {};
  }
}

/**
 * localStorage takes about 5 million characters in all, and the settings and
 * the cards of switched-off devices are in there too.
 *
 * shortcut: past this the tray card shows the products' own pictures; let it
 * read the store when somebody chooses that many.
 */
const COPY_MAX = 3_000_000;

function writeLocal(storeKey: string, map: ImageMap) {
  try {
    const copy = JSON.stringify(map);
    if (copy.length > COPY_MAX) localStorage.removeItem(storeKey);
    else localStorage.setItem(storeKey, copy);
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
          const stored = await store.get<ImageMap>(storeKey);
          // Only a store that was read can be written back.
          storeRef.current = store;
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
      if (pictureOf(mapRef.current, name)) return false;
      await persist({ ...mapRef.current, [imageKey(name)]: dataUri });
      return true;
    },
    [persist],
  );

  const clearImage = useCallback(
    async (name: string) => {
      await persist(without(mapRef.current, name));
    },
    [persist],
  );

  /** Keep the picture attached when a device is renamed. */
  const moveImage = useCallback(
    async (fromName: string, toName: string) => {
      const picture = pictureOf(mapRef.current, fromName);
      const to = imageKey(toName);
      if (imageKey(fromName) === to || !picture) return;
      await persist({ ...without(mapRef.current, fromName), [to]: picture });
    },
    [persist],
  );

  const imageFor = useCallback((name: string) => pictureOf(map, name), [map]);

  return { ready, imageFor, setImage, setImageIfAbsent, clearImage, moveImage };
}
