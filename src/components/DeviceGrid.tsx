// Copyright (c) 2026 AxthrowA. All rights reserved.
import type { RefObject } from "react";
import { useTranslation } from "react-i18next";
import { brandHasMark } from "./BrandLogo";
import { DeviceCard } from "./DeviceCard";
import { useSettings } from "../context/SettingsContext";
import { useBatteryHistory } from "../hooks/useBatteryHistory";
import type { BatteryReading, DeviceReading } from "../lib/bridge";
import { rememberCharge, type ChargeMemory } from "../lib/chargeMemory";
import { formatDuration, remainingEstimate } from "../lib/chargeStats";
import { levelRange } from "../lib/history";
import { forgetAutoImage, markAutoImage, type DeviceColour } from "../lib/deviceImage";
import { hasDeviceSettings } from "../lib/capabilities";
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
  onOpenSettings,
  onOpenStats,
}: DeviceGridProps) {
  const { t } = useTranslation();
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

      <div className="device-grid" data-columns={settings.deviceColumns}>
        {cards.map((raw, index) => {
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
          const samples = device.historyKey ? history[device.historyKey] : undefined;
          const range = samples ? levelRange(samples, Date.now() - TREND_DAYS * 86_400_000) : null;
          // Only while it is running on its own battery, and only from its own measured use.
          const remaining = device.ok && !device.charging ? remainingEstimate(device) : null;
          return (
            <DeviceCard
              key={artwork || `${device.brand}-${index}`}
              device={device}
              index={index}
              chargingLabel={t("charging")}
              fullLabel={t("fullyCharged")}
              offlineLabel={t("offline")}
              onForget={!device.ok && !device.present ? () => onForget(artwork) : undefined}
              forgetLabel={t("forgetDevice")}
              detectedLabel={t("detected")}
              identifiedByHardwareLabel={t("identifiedByHardware")}
              identifiedByNameLabel={t("identifiedByName")}
              locale={settings.locale}
              logo={logo}
              onPickLogo={() => onPickLogo(artwork)}
              onClearLogo={() => void clearLogo(clearLogoKey)}
              pickLogoLabel={t("pickLogo")}
              clearLogoLabel={t("removeLogo")}
              unverifiedLabel={t("unverified")}
              unverifiedHint={t("unverifiedHint")}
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
  );
}
