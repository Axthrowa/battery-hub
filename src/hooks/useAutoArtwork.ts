// Copyright (c) 2026 AxthrowA. All rights reserved.
import { useEffect, useRef, useState } from "react";
import { brandHasMark } from "../components/BrandLogo";
import type { DeviceReading, DeviceSnapshot } from "../lib/bridge";
import { isTauri } from "../lib/bridge";
import { visibleDevices } from "../lib/chargeMemory";
import {
  clearImageLookup,
  imageAttemptId,
  imageLookupBusy,
  imageMissed,
  lookupBrandLogo,
  adoptLegacyAutoImage,
  autoImage,
  autoImageStale,
  lookupDeviceColours,
  lookupDeviceImage,
  markAutoImage,
  markImageLookup,
  rememberImageMiss,
  type DeviceColour,
} from "../lib/deviceImage";
import { ColourAsks } from "../lib/colourAsks";
import { deviceIdentity } from "../lib/identity";
import type { useCardImages } from "../lib/images";
import type { useLogos } from "../lib/logos";

function artworkKey(device: DeviceReading): string {
  return deviceIdentity(device);
}

/**
 * Pictures the app finds by itself: the product picture and the colours a
 * model comes in from the product database, a brand's logo, and moving
 * pictures stored under an older key to the stable one. A picture the user
 * chose is never replaced.
 */
export function useAutoArtwork(
  devices: DeviceSnapshot | null,
  logos: ReturnType<typeof useLogos>,
  cardImages: ReturnType<typeof useCardImages>,
) {
  const { logosReady, logoFor, setLogoIfAbsent, moveLogo } = logos;
  const { cardImagesReady, cardImageFor, setCardImage, setCardImageIfAbsent, moveCardImage } =
    cardImages;

  // The colours each model comes in.
  const [colours, setColours] = useState<Record<string, DeviceColour[]>>({});
  const askedColours = useRef(new ColourAsks());
  useEffect(() => {
    if (!isTauri && !import.meta.env.DEV) return;
    for (const device of visibleDevices(devices)) {
      const key = deviceIdentity(device);
      const model = (device.model || device.product).trim();
      if (!key || model.length < 3 || !askedColours.current.due(key, Date.now())) continue;
      void lookupDeviceColours(device.brandLabel, model).then(({ colours: found, complete }) => {
        if (!complete) askedColours.current.failed(key, Date.now());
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
        const found = colour ? await lookupDeviceColours(device.brandLabel, model) : null;
        const chosen = found?.colours.find((c) => c.name === colour)?.image;
        // The chosen colour may be the picture that did not arrive: keep the card's own then.
        const uri = chosen ?? (found?.complete === false ? null : await lookupDeviceImage(device.brandLabel, model));
        clearImageLookup(attempt);
        if (uri === undefined) continue;
        if (!uri) {
          rememberImageMiss(attempt);
          continue;
        }
        if (cancelled) return;
        // Marked first, so the card never draws it as a backdrop in between.
        markAutoImage(key, colour);
        if (stale) await setCardImage(key, uri);
        else await setCardImageIfAbsent(key, uri);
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

  return colours;
}
