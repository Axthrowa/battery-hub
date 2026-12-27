// Copyright (c) 2026 AxthrowA. All rights reserved.
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { AddDeviceModal } from "./components/AddDeviceModal";
import { AppFooter } from "./components/AppFooter";
import { AppHeader } from "./components/AppHeader";
import { AssistantModal } from "./components/AssistantModal";
import { ChargeStatsModal } from "./components/ChargeStatsModal";
import { DeviceGrid } from "./components/DeviceGrid";
import { DeviceSettingsModal } from "./components/DeviceSettingsModal";
import { OverviewPanel } from "./components/OverviewPanel";
import { PollingTestModal } from "./components/PollingTestModal";
import { SettingsModal } from "./components/SettingsModal";
import { useSettings } from "./context/SettingsContext";
import { useAutoArtwork } from "./hooks/useAutoArtwork";
import { useDeviceStream } from "./hooks/useDeviceStream";
import { useSettingsDevice } from "./hooks/useSettingsDevice";
import { EVENT_OPEN_DEVICE_SETTINGS, isLow, onEvent, takePendingDeviceSettings, type DeviceReading } from "./lib/bridge";
import { ImageCropModal } from "./components/ImageCropModal";
import { movedSettings, type CardKeys } from "./lib/cardKeys";
import { rememberCharge, visibleDevices, type ChargeMemory } from "./lib/chargeMemory";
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
import { forgetAutoImage } from "./lib/deviceImage";
import { pickLogoFile, useLogos } from "./lib/logos";
import { deviceIdentity } from "./lib/identity";
import { arrangeCards, togglePinned, withHidden, withOrder, withoutHidden } from "./lib/deviceOrder";

export default function App() {
  const { settings, ready, update } = useSettings();
  const logos = useLogos();
  const cardImages = useCardImages();
  const { setLogo, clearLogo, moveLogo, logoFor } = logos;
  const { setCardImage, moveCardImage } = cardImages;
  const [statsId, setStatsId] = useState<string | null>(null);
  const [settingsId, setSettingsId] = useState<string | null>(null);
  // The HUD's picture asks for one device's settings, the tray card for the app's ("").
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let gone = false;
    // The HUD leaves the device with the app: asked on load, in case this
    // window was just rebuilt for it, and again on every event.
    const take = () =>
      void takePendingDeviceSettings().then((id) => {
        if (gone || id == null) return;
        if (id === "") setSettingsOpen(true);
        else setSettingsId(id);
      });
    take();
    void onEvent(EVENT_OPEN_DEVICE_SETTINGS, take).then((fn) => {
      if (gone) fn();
      else unlisten = fn;
    });
    return () => {
      gone = true;
      unlisten?.();
    };
  }, []);
  const [statsHold, setStatsHold] = useState<DeviceReading | null>(null);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [pollingOpen, setPollingOpen] = useState(false);
  const [assistantOpen, setAssistantOpen] = useState(false);
  const [addOpen, setAddOpen] = useState(false);
  const [cropping, setCropping] = useState<{
    file: File;
    target: ImageTarget;
    resolve: (uri: string | null) => void;
  } | null>(null);
  const devicesFrame = useRef<HTMLElement>(null);
  const chargeMemory = useRef(new Map<string, ChargeMemory>());
  const remembered = useRef(loadRemembered());
  const [rememberedVersion, setRememberedVersion] = useState(0);
  const openSettings = useCallback(() => setSettingsOpen(true), []);
  const { reading, devices: latest, refreshing, searching, refresh } = useDeviceStream();
  // A poll under way at a rename still brings the old name once or twice,
  // which would leave a second, disconnected card behind.
  const renamedAt = useRef(new Map<string, number>());
  const devices = useMemo(() => {
    const old = (device: DeviceReading) => Date.now() - (renamedAt.current.get(deviceIdentity(device)) ?? 0) < 60_000;
    return latest?.devices.some(old) ? { ...latest, devices: latest.devices.filter((device) => !old(device)) } : latest;
  }, [latest, rememberedVersion]);
  const settingsDevice = useSettingsDevice(devices, settingsId);
  const colours = useAutoArtwork(devices, logos, cardImages);

  // Saves are spaced out while polling; write the latest "last seen" times
  // when the window goes away.
  useEffect(() => {
    const flush = () => saveRemembered(remembered.current);
    window.addEventListener("pagehide", flush);
    return () => window.removeEventListener("pagehide", flush);
  }, []);

  useEffect(() => {
    if (!statsId) return;
    const live = visibleDevices(devices).find((device) => deviceIdentity(device) === statsId);
    if (live) setStatsHold(rememberCharge(live, chargeMemory.current));
  }, [devices, statsId]);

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

  const allCards = useMemo(
    () => withRemembered(visibleDevices(devices), remembered.current),
    [devices, rememberedVersion],
  );
  const { shown: cards, hidden: hiddenCards } = useMemo(
    () => arrangeCards(allCards, deviceIdentity, settings.pinnedDevices, settings.hiddenDevices, settings.deviceOrder),
    [allCards, settings.pinnedDevices, settings.hiddenDevices, settings.deviceOrder],
  );
  const togglePin = useCallback(
    (id: string) => void update({ pinnedDevices: togglePinned(settings.pinnedDevices, id) }),
    [update, settings.pinnedDevices],
  );
  const arrange = useCallback(
    (ids: string[]) => void update({ deviceOrder: withOrder(settings.deviceOrder, allCards.map(deviceIdentity), ids, settings.pinnedDevices) }),
    [update, allCards, settings.deviceOrder, settings.pinnedDevices],
  );
  const hideCard = useCallback(
    (id: string, historyKey: string | null | undefined) =>
      void update({ hiddenDevices: withHidden(settings.hiddenDevices, id, historyKey) }),
    [update, settings.hiddenDevices],
  );
  const showCard = useCallback(
    (id: string) => void update({ hiddenDevices: withoutHidden(settings.hiddenDevices, id) }),
    [update, settings.hiddenDevices],
  );
  const forgetCard = useCallback((id: string) => {
    if (remembered.current.delete(id)) {
      saveRemembered(remembered.current);
      setRememberedVersion((version) => version + 1);
    }
  }, []);
  // A card's pictures and settings are kept under its name and history key:
  // carry them over when those change.
  const moveCards = useCallback(
    async (moves: [CardKeys, CardKeys][]) => {
      const patch = movedSettings(settings, moves);
      if (Object.keys(patch).length > 0) void update(patch);
      for (const [from, to] of moves) {
        if (from.identity === to.identity) continue;
        forgetCard(from.identity);
        await renameArtwork(from.identity, to.identity);
      }
    },
    [settings, update, forgetCard, renameArtwork],
  );
  const renameDevice = useCallback(
    async (from: string, to: string, keys: [CardKeys, CardKeys] | null) => {
      // The add-device window shows logos under the bare name.
      await renameArtwork(from, to);
      if (!keys) return;
      renamedAt.current.set(keys[0].identity, Date.now());
      renamedAt.current.delete(keys[1].identity);
      await moveCards([keys]);
    },
    [renameArtwork, moveCards],
  );
  // A newer version may name a device differently (`former_keys` in history.rs).
  const { logosReady } = logos;
  const { cardImagesReady } = cardImages;
  useEffect(() => {
    if (!ready || !logosReady || !cardImagesReady) return;
    const moves = (devices?.devices ?? []).flatMap((device): [CardKeys, CardKeys][] =>
      device.movedFrom && device.historyKey
        ? [[device.movedFrom, { identity: deviceIdentity(device), historyKey: device.historyKey }]]
        : [],
    );
    if (moves.length > 0) void moveCards(moves);
  }, [devices, ready, logosReady, cardImagesReady, moveCards]);
  const onlineCount = cards.filter((device) => device.ok).length;
  const lowCount = cards.filter(isLow).length;
  const chargingCount = cards.filter((device) => device.ok && device.charging && !device.full).length;

  return (
    <div className="app-shell">
      <AppHeader
        onOpenAssistant={() => setAssistantOpen(true)}
        onOpenPolling={() => setPollingOpen(true)}
        onOpenSettings={openSettings}
      />

      <main className="contents">
      <OverviewPanel
        searching={searching}
        onlineCount={onlineCount}
        lowCount={lowCount}
        chargingCount={chargingCount}
      />

      <DeviceGrid
        frameRef={devicesFrame}
        cards={cards}
        chargeMemory={chargeMemory.current}
        colours={colours}
        searching={searching}
        reading={reading}
        logos={logos}
        cardImages={cardImages}
        onPickLogo={(key) => void pickLogo(key)}
        onPickCardImage={(key, frame) => void pickCardImage(key, frame)}
        onForget={forgetCard}
        pinned={settings.pinnedDevices}
        hiddenCards={hiddenCards}
        onTogglePin={togglePin}
        onArrange={arrange}
        onHide={hideCard}
        onShow={showCard}
        onOpenSettings={setSettingsId}
        onOpenStats={(key, device) => {
          setStatsId(key);
          setStatsHold(device);
        }}
      />
      </main>

      <AppFooter
        refreshing={refreshing}
        ready={ready}
        onRefresh={() => void refresh()}
        onAddDevice={() => setAddOpen(true)}
      />

      <PollingTestModal open={pollingOpen} onClose={() => setPollingOpen(false)} />
      <AssistantModal
        open={assistantOpen}
        onClose={() => setAssistantOpen(false)}
        devices={visibleDevices(devices)}
      />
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
        onRename={renameDevice}
      />
      <DeviceSettingsModal device={settingsDevice} onClose={() => setSettingsId(null)} />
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
