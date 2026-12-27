// Copyright (c) 2026 AxthrowA. All rights reserved.
import type { DeviceReading } from "./bridge";
import { deviceIdentity } from "./identity";

const REMEMBERED_KEY = "bh.rememberedCards";

/** Cards of devices that once gave a battery reading, kept across restarts
 * so a device that drops off the air stays on screen as "offline" with its
 * artwork instead of vanishing. */
export function loadRemembered(): Map<string, DeviceReading> {
  try {
    const raw = localStorage.getItem(REMEMBERED_KEY);
    const list = raw ? (JSON.parse(raw) as DeviceReading[]) : [];
    return new Map(list.map((device) => [deviceIdentity(device), device]));
  } catch {
    return new Map();
  }
}

export function saveRemembered(memory: Map<string, DeviceReading>) {
  try {
    localStorage.setItem(REMEMBERED_KEY, JSON.stringify([...memory.values()]));
  } catch {
    // Storage unavailable: cards are still remembered for this session.
  }
}

/** A fresh reading only moves the "last seen" time; storing that on every
 * poll rewrote the whole list every few seconds. Closing the window writes it too. */
const SAVE_INTERVAL_MS = 60 * 60_000;
let lastSavedAtMs = 0;

/** Live cards first, then remembered ones that are no longer reported. */
export function withRemembered(live: DeviceReading[], memory: Map<string, DeviceReading>): DeviceReading[] {
  let changed = false;
  let urgent = false;
  for (const device of live) {
    if (!device.ok) continue;
    const id = deviceIdentity(device);
    const previous = memory.get(id);
    // Some polls arrive without the Windows thumbnail; keep the last one.
    const stored = { ...device, image: device.image ?? previous?.image ?? null };
    if (!previous || previous.updatedAtMs !== stored.updatedAtMs) {
      memory.set(id, stored);
      changed = true;
      urgent ||= !previous || previous.image !== stored.image;
    }
  }
  const now = Date.now();
  if (changed && (urgent || now - lastSavedAtMs >= SAVE_INTERVAL_MS)) {
    lastSavedAtMs = now;
    saveRemembered(memory);
  }
  const claimed = new Set(live.map(deviceIdentity));
  // A receiver whose device is off is reported under the receiver's own name.
  // When it is plainly the same hardware as a remembered card, show that card
  // (its name and artwork) as detected instead of adding a second one.
  const shown = live.map((device) => {
    if (device.ok) return device;
    const match = receiverMatch(
      device,
      [...memory.entries()].filter(([id]) => !claimed.has(id)),
    );
    if (!match) return device;
    claimed.add(match[0]);
    return { ...match[1], ok: false, present: true, charging: false, full: false, error: device.error };
  });
  const gone = [...memory.entries()]
    .filter(([id]) => !claimed.has(id))
    .map(([, device]) => ({ ...device, ok: false, present: false, charging: false, full: false }));
  return [...shown, ...gone];
}

/** Works for any reader, including ones added later: matching hardware ids
 * decide when both sides carry them; otherwise a lone remembered card of the
 * same brand and a compatible kind is taken to be the device behind it. */
function receiverMatch(
  placeholder: DeviceReading,
  remembered: [string, DeviceReading][],
): [string, DeviceReading] | undefined {
  const candidates = remembered.filter(([, known]) => {
    if (placeholder.brand !== known.brand) return false;
    const kindFits =
      placeholder.kind === "device" || known.kind === "device" || placeholder.kind === known.kind;
    if (!kindFits) return false;
    return !placeholder.vendorId || !known.vendorId || placeholder.vendorId === known.vendorId;
  });
  const byIds = candidates.filter(
    ([, known]) => placeholder.vendorId && placeholder.vendorId === known.vendorId,
  );
  if (byIds.length === 1) return byIds[0];
  return candidates.length === 1 ? candidates[0] : undefined;
}

