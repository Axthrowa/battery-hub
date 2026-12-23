// Copyright (c) 2026 AxthrowA. All rights reserved.
import { useRef, useState, type RefObject } from "react";
import { useTranslation } from "react-i18next";
import { brandHasMark } from "./BrandLogo";
import { DeviceCard } from "./DeviceCard";
import { useSettings } from "../context/SettingsContext";
import { useBatteryHistory } from "../hooks/useBatteryHistory";
import { useCardDrag } from "../hooks/useCardDrag";
import type { BatteryReading, DeviceReading } from "../lib/bridge";
import { rememberCharge, type ChargeMemory } from "../lib/chargeMemory";
import { formatDuration, remainingEstimate } from "../lib/chargeStats";
import { levelRange } from "../lib/history";
import { forgetAutoImage, markAutoImage, type DeviceColour } from "../lib/deviceImage";
import { hasDeviceSettings } from "../lib/capabilities";
import { inOrder } from "../lib/deviceOrder";
import { deviceIdentity } from "../lib/identity";
import type { useCardImages } from "../lib/images";
import type { useLogos } from "../lib/logos";

const TREND_DAYS = 7;

interface DeviceGridProps {
  frameRef: RefObject<HTMLElement | null>;
  cards: DeviceReading[];
  chargeMemory: Map<string, ChargeMemory>;
  colours: Record<string, DeviceColour[]>;
  searching: boolean;
  reading: BatteryReading | null;
  logos: ReturnType<typeof useLogos>;
  cardImages: ReturnType<typeof useCardImages>;
  onPickLogo: (key: string) => void;
  onPickCardImage: (key: string, frame: HTMLElement | null) => void;
  onForget: (key: string) => void;
  /** Card identities shown first. */
  pinned: readonly string[];
  /** Cards the user put away, listed under the grid to bring back. */
  hiddenCards: DeviceReading[];
  onTogglePin: (key: string) => void;
  /** The cards in the order the user has just given them. */
  onArrange: (keys: string[]) => void;
  onHide: (key: string, historyKey: string | null | undefined) => void;
  onShow: (key: string) => void;
  onOpenSettings: (key: string) => void;
  onOpenStats: (key: string, device: DeviceReading) => void;
}

/** The devices frame: its heading, one card per device, and the empty state. */
export function DeviceGrid({
  frameRef,
  cards,
  chargeMemory,
  colours,
  searching,
  reading,
  logos,
  cardImages,
  onPickLogo,
  onPickCardImage,
  onForget,
  pinned,
  hiddenCards,
  onTogglePin,
  onArrange,
  onHide,
  onShow,
  onOpenSettings,
  onOpenStats,
}: DeviceGridProps) {
  const [showHidden, setShowHidden] = useState(false);
  const { t } = useTranslation();
  const grid = useRef<HTMLDivElement>(null);
  /** Said by a screen reader: where the card that was moved is now. */
  const [moved, setMoved] = useState("");
  const nameOf = (device: DeviceReading) => device.model.trim() || device.product.trim() || device.brandLabel;
  const { order, onPointerDown, onKeyDown } = useCardDrag({
    gridRef: grid,
    frameRef,
    ids: [...new Set(cards.map(deviceIdentity).filter(Boolean))],
    // The pinned cards stay on top.
    mayReplace: (id, other) => pinned.includes(id) === pinned.includes(other),
    onArrange: (ids, id) => {
      const card = cards.find((device) => deviceIdentity(device) === id);
      setMoved(card ? t("cardMoved", { name: nameOf(card), place: ids.indexOf(id) + 1, count: ids.length }) : "");
      onArrange(ids);
    },
  });
  const { settings } = useSettings();
  const { logoFor, clearLogo } = logos;
  const { cardImageFor, setCardImage, clearCardImage } = cardImages;
  const history = useBatteryHistory(
    cards.map((device) => device.historyKey).filter((key): key is string => !!key),
    TREND_DAYS,
  );
  const units = { day: t("dayLong"), hour: t("hourLong"), minute: t("minuteLong") };

  return (
    <section
      ref={frameRef}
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

      <p className="sr-only" role="status">{moved}</p>
      <div
        ref={grid}
        className="device-grid"
        data-columns={settings.deviceColumns}
        data-movable={cards.length > 1 || undefined}
        onPointerDown={onPointerDown}
        onKeyDown={onKeyDown}
        onDragStart={(event) => event.preventDefault()}
      >
        {(order ? inOrder(cards, deviceIdentity, order) : cards).map((raw, index, all) => {
          const device = rememberCharge(raw, chargeMemory);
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
          // A level that misbehaves says why; a taught byte gone still keeps its own hint.
          const doubts = (device.doubts ?? []).flatMap((doubt) =>
            doubt === "jump" ? [t("doubtJump")] : doubt === "sourcesDisagree" ? [t("doubtSourcesDisagree")] : [],
          );
          const samples = device.historyKey ? history[device.historyKey] : undefined;
          const range = samples ? levelRange(samples, Date.now() - TREND_DAYS * 86_400_000) : null;
          // Only while it is running on its own battery, and only from its own measured use.
          const remaining = device.ok && !device.charging ? remainingEstimate(device) : null;
          return (
            <DeviceCard
              // Two devices of one model share an identity.
              key={`${artwork || device.brand}-${all.slice(0, index).filter((other) => deviceIdentity(other) === artwork).length}`}
              id={artwork}
              device={device}
              index={index}
              chargingLabel={t("charging")}
              fullLabel={t("fullyCharged")}
              offlineLabel={t("offline")}
              onForget={!device.ok && !device.present ? () => onForget(artwork) : undefined}
              forgetLabel={t("forgetDevice")}
              pinned={pinned.includes(artwork)}
              onTogglePin={() => onTogglePin(artwork)}
              pinLabel={t("pinDevice")}
              unpinLabel={t("unpinDevice")}
              onHide={() => onHide(artwork, device.historyKey)}
              hideLabel={t("hideDevice")}
              detectedLabel={t("detected")}
              identifiedByHardwareLabel={t("identifiedByHardware")}
              identifiedByNameLabel={t("identifiedByName")}
              locale={settings.locale}
              logo={logo}
              onPickLogo={() => onPickLogo(artwork)}
              onClearLogo={() => void clearLogo(clearLogoKey)}
              pickLogoLabel={t("pickLogo")}
              clearLogoLabel={t("removeLogo")}
              unverifiedLabel={doubts.length ? t("doubtful") : t("unverified")}
              unverifiedHint={doubts.length ? doubts.join(" · ") : t("unverifiedHint")}
              image={cardImage}
              onPickImage={(frame) => onPickCardImage(artwork, frame)}
              onClearImage={() => {
                forgetAutoImage(clearImageKey);
                void clearCardImage(clearImageKey);
              }}
              pickImageLabel={t("cardImage")}
              clearImageLabel={t("removeCardImage")}
              colours={colours[artwork]}
              onPickColour={(colour) => {
                markAutoImage(artwork, colour.name);
                void setCardImage(artwork, colour.image);
              }}
              colourLabel={t("cardColour")}
              batteryLevelLabel={t("batteryLevel")}
              updatedLabel={t("updatedAt")}
              lowBatteryLabel={t("lowBatteryCount")}
              healthyLabel={t("batteryNormal")}
              fullAtLabel={t("fullAt")}
              statsLabel={t("stats")}
              onOpenSettings={device.ok && hasDeviceSettings(device) ? () => onOpenSettings(artwork) : undefined}
              settingsLabel={t("deviceSettings")}
              firmwareLabel={t("firmware")}
              noBatteryLabel={t("noBattery")}
              history={samples}
              trendLabel={range ? t("trendLabel", { days: TREND_DAYS, min: range[0], max: range[1] }) : undefined}
              remainingText={remaining != null ? t("estimatedLeft", { time: formatDuration(remaining, units) }) : null}
              onOpenStats={() => onOpenStats(artwork, device)}
            />
          );
        })}
      </div>

      {hiddenCards.length > 0 ? (
        <div className="hidden-devices">
          <button
            type="button"
            className="hidden-devices-toggle"
            aria-expanded={showHidden}
            aria-controls="hidden-devices-list"
            onClick={() => setShowHidden((open) => !open)}
          >
            <svg viewBox="0 0 24 24" className="h-3.5 w-3.5" fill="none" stroke="currentColor" strokeWidth={1.8} strokeLinecap="round" strokeLinejoin="round" aria-hidden>
              <path d={showHidden ? "m6 15 6-6 6 6" : "m6 9 6 6 6-6"} />
            </svg>
            {t("hiddenDevices", { count: hiddenCards.length })}
          </button>
          {showHidden ? (
            <ul id="hidden-devices-list" className="hidden-devices-list" aria-describedby="hidden-devices-hint">
              {hiddenCards.map((device) => {
                const id = deviceIdentity(device);
                const name = nameOf(device);
                return (
                  <li key={id}>
                    <span className="hidden-device-name" title={name}>{name}</span>
                    <span className="hidden-device-level">
                      {device.ok && device.percent !== null ? `${device.percent}%` : device.present ? t("detected") : t("offline")}
                    </span>
                    <button type="button" onClick={() => onShow(id)} aria-label={t("showDeviceNamed", { name })}>
                      {t("showDevice")}
                    </button>
                  </li>
                );
              })}
            </ul>
          ) : null}
          {showHidden ? (
            <p id="hidden-devices-hint" className="hidden-devices-hint">{t("hiddenDevicesHint")}</p>
          ) : null}
        </div>
      ) : null}

      {cards.length === 0 && hiddenCards.length === 0 ? (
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
  );
}
