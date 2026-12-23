// Copyright (c) 2026 AxthrowA. All rights reserved.
import { useEffect, useId, useRef, useState } from "react";
import type { CSSProperties } from "react";
import { isEstimated, isLow, levelNumber, type DeviceReading } from "../lib/bridge";
import type { HistorySample } from "../lib/history";
import { BatterySparkline } from "./BatteryTrend";
import type { DeviceColour } from "../lib/deviceImage";
import { TransportIcon } from "./TransportIcon";
import { TrustBadge } from "./TrustBadge";
import { keepsCardBackground } from "../lib/images";
import { BrandLogo, brandAccent } from "./BrandLogo";
import { levelColor } from "./BatteryRing";
import { DeviceArtwork } from "./DeviceArtwork";
import { BatteryGlyph } from "./BatteryGlyph";
import { intlLocale } from "../i18n/locales";

/** Nothing left to take — the cable can come out. */
function FullMark({ color, title }: { color: string; title?: string }) {
  return (
    <svg
      viewBox="0 0 24 24"
      className="ml-1.5 h-6 w-6 shrink-0 self-center"
      fill="none"
      stroke={color}
      strokeWidth={2.2}
      strokeLinecap="round"
      strokeLinejoin="round"
      role="img"
      aria-label={title}
    >
      {title ? <title>{title}</title> : null}
      <circle cx="12" cy="12" r="9" />
      <path d="m8 12.4 2.8 2.8L16.2 9.8" />
    </svg>
  );
}

/** The affordance for giving a card its own backdrop. */
function PaletteIcon() {
  return (
    <svg viewBox="0 0 24 24" className="h-3.5 w-3.5" fill="none" stroke="currentColor" strokeWidth={1.8} strokeLinecap="round" strokeLinejoin="round" aria-hidden>
      <path d="M12 3a9 9 0 0 0 0 18c1.1 0 1.7-.8 1.7-1.6 0-.5-.2-.9-.5-1.2-.3-.3-.5-.7-.5-1.2 0-.9.8-1.6 1.7-1.6H16a5 5 0 0 0 5-5c0-4-4-7.4-9-7.4Z" />
      <circle cx="7.5" cy="11" r="1" />
      <circle cx="10" cy="7.5" r="1" />
      <circle cx="14.5" cy="7.5" r="1" />
    </svg>
  );
}

function ImageIcon() {
  return (
    <svg viewBox="0 0 24 24" className="h-3.5 w-3.5" fill="none" stroke="currentColor" strokeWidth={1.8}>
      <rect x="3" y="4" width="18" height="16" rx="2.5" />
      <circle cx="8.5" cy="9.5" r="1.6" />
      <path strokeLinecap="round" strokeLinejoin="round" d="m3.5 17 5-4.5 4 3.5 3-2.5 5 4" />
    </svg>
  );
}

/** Mains power, at the size of the percentage it sits next to. */
function ChargingBolt({ color, title }: { color: string; title?: string }) {
  return (
    <svg
      viewBox="0 0 24 24"
      className="ml-1.5 h-6 w-6 shrink-0 self-center"
      fill={color}
      role="img"
      aria-label={title}
    >
      {title ? <title>{title}</title> : null}
      <path d="M13.5 2 4 13.4h6.2L9.8 22 20 10.3h-6.6z" />
    </svg>
  );
}

interface DeviceCardProps {
  /** The card's identity, by which it is moved. */
  id: string;
  device: DeviceReading;
  index: number;
  chargingLabel: string;
  fullLabel: string;
  offlineLabel: string;
  /** Offered on a card kept from an earlier connection. */
  onForget?: () => void;
  forgetLabel?: string;
  /** Pinned cards come first; the button says which way it will go. */
  pinned?: boolean;
  onTogglePin?: () => void;
  pinLabel?: string;
  unpinLabel?: string;
  /** Puts the card away; the tray then leaves it out as well. */
  onHide?: () => void;
  hideLabel?: string;
  detectedLabel: string;
  identifiedByHardwareLabel: string;
  identifiedByNameLabel: string;
  locale: string;
  logo?: string;
  onPickLogo?: () => void;
  onClearLogo?: () => void;
  pickLogoLabel?: string;
  clearLogoLabel?: string;
  unverifiedLabel?: string;
  unverifiedHint?: string;
  /** A backdrop of the user's own, cropped on import — see `lib/images.ts`. */
  image?: string;
  /** Handed the card element, so the picture is cut to the frame it will fill. */
  onPickImage?: (frame: HTMLElement | null) => void;
  onClearImage?: () => void;
  pickImageLabel?: string;
  clearImageLabel?: string;
  /** The colours this model comes in; picking one makes it the card image. */
  colours?: DeviceColour[];
  onPickColour?: (colour: DeviceColour) => void;
  colourLabel?: string;
  batteryLevelLabel: string;
  updatedLabel: string;
  lowBatteryLabel: string;
  healthyLabel: string;
  fullAtLabel: string;
  statsLabel: string;
  onOpenStats: () => void;
  /** Opens the device settings; absent when the device offers none. */
  onOpenSettings?: () => void;
  settingsLabel?: string;
  /** "Firmware", for the version shown on the card. */
  firmwareLabel?: string;
  /** Shown instead of a level for a wired device that has no battery. */
  noBatteryLabel?: string;
  /** The last seven days of readings, for the sparkline. */
  history?: HistorySample[];
  /** What the sparkline shows, for screen readers. */
  trendLabel?: string;
  /** "Tahmini ≈ 2 gün 4 saat", or nothing when there is no estimate. */
  remainingText?: string | null;
}

export function DeviceCard({
  device,
  index,
  id,
  chargingLabel,
  fullLabel,
  offlineLabel,
  onForget,
  forgetLabel,
  pinned,
  onTogglePin,
  pinLabel,
  unpinLabel,
  onHide,
  hideLabel,
  detectedLabel,
  identifiedByHardwareLabel,
  identifiedByNameLabel,
  locale,
  logo,
  onPickLogo,
  onClearLogo,
  pickLogoLabel,
  clearLogoLabel,
  unverifiedLabel,
  unverifiedHint,
  image,
  onPickImage,
  onClearImage,
  pickImageLabel,
  clearImageLabel,
  colours,
  onPickColour,
  colourLabel,
  batteryLevelLabel,
  updatedLabel,
  lowBatteryLabel,
  healthyLabel,
  fullAtLabel,
  statsLabel,
  onOpenStats,
  onOpenSettings,
  settingsLabel,
  firmwareLabel,
  noBatteryLabel,
  history,
  trendLabel,
  remainingText,
}: DeviceCardProps) {
  const frame = useRef<HTMLElement>(null);
  const nameId = useId();
  const [colourMenu, setColourMenu] = useState(false);
  const colourAnchor = useRef<HTMLSpanElement>(null);
  const colourButton = useRef<HTMLButtonElement>(null);
  // A click anywhere outside the palette, or Escape, closes it; opening it
  // puts the keyboard on the first colour.
  useEffect(() => {
    if (!colourMenu) return;
    colourAnchor.current?.querySelector<HTMLElement>('[role="menuitem"]')?.focus();
    const close = (event: PointerEvent) => {
      if (!colourAnchor.current?.contains(event.target as Node)) setColourMenu(false);
    };
    const escape = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      // Only this menu closes, not a dialog behind it.
      event.preventDefault();
      setColourMenu(false);
      colourButton.current?.focus();
    };
    document.addEventListener("pointerdown", close);
    document.addEventListener("keydown", escape);
    return () => {
      document.removeEventListener("pointerdown", close);
      document.removeEventListener("keydown", escape);
    };
  }, [colourMenu]);
  const online = device.ok;
  const percent = device.percent;
  const color = levelColor(percent, online);
  const accent = brandAccent(device.brand);
  const displayName = device.model.trim() || device.product.trim() || device.brandLabel;
  const makerParts = [device.manufacturer.trim(), device.brandLabel.trim()].filter(
    (value, position, values) =>
      value && values.findIndex((candidate) => candidate.toLowerCase() === value.toLowerCase()) === position,
  );
  const makerLabel = makerParts.join(" · ") || device.brand;
  const identityHint = device.catalogId
    ? device.identityConfidence === "hardware"
      ? identifiedByHardwareLabel
      : identifiedByNameLabel
    : undefined;
  const timeLabel = device.updatedAtMs
    ? new Date(device.updatedAtMs).toLocaleTimeString(intlLocale(locale, "en-US"), {
        hour: "2-digit",
        minute: "2-digit",
        second: "2-digit",
      })
    : "--:--:--";
  const fullAt = device.fullChargedAtMs
    ? new Date(device.fullChargedAtMs).toLocaleString(intlLocale(locale, "en-US"), {
        day: "2-digit",
        month: "2-digit",
        year: "numeric",
        hour: "2-digit",
        minute: "2-digit",
      })
    : null;
  const sensor = device.mouseConfig;
  const sensorLabel = sensor
    ? [sensor.dpi ? `${sensor.dpi} DPI` : null, sensor.pollingHz ? `${sensor.pollingHz} Hz` : null]
        .filter(Boolean)
        .join(" · ")
    : "";
  // Every stage, the active one bracketed: "800 · 1200 · [1600] · 1950".
  const sensorTitle = sensor
    ? sensor.stages
        .map((dpi, slot) => (dpi === 0 ? null : slot === sensor.stage ? `[${dpi}]` : `${dpi}`))
        .filter(Boolean)
        .join(" · ")
    : undefined;
  // The catalogue's own illustration fills a card no picture was chosen for.
  const backdrop = image ?? device.catalogImage ?? undefined;
  const cutout = keepsCardBackground(backdrop);
  const imageStyle: CSSProperties | null = !backdrop
    ? null
    : cutout
      ? {
          backgroundImage:
            "linear-gradient(180deg," +
            " color-mix(in srgb, var(--ui-surface) 84%, transparent)," +
            " color-mix(in srgb, var(--ui-surface) 42%, transparent) 36%," +
            " color-mix(in srgb, var(--ui-surface) 48%, transparent) 64%," +
            " color-mix(in srgb, var(--ui-surface) 88%, transparent))," +
            `url(${backdrop})`,
          backgroundRepeat: "no-repeat",
          backgroundPosition: "center",
          backgroundSize: "auto, contain",
        }
      : {
          backgroundImage:
            "linear-gradient(180deg," +
            " color-mix(in srgb, var(--color-ink-850) 50%, transparent)," +
            " color-mix(in srgb, var(--color-ink-850) 84%, transparent))," +
            `url(${backdrop})`,
          backgroundSize: "cover",
          backgroundPosition: "center",
        };

  return (
    <article
      ref={frame}
      aria-labelledby={nameId}
      aria-keyshortcuts={id ? "Alt+ArrowUp Alt+ArrowDown" : undefined}
      data-card={id}
      className={`device-card card-enter group${backdrop ? " has-image" : ""}${cutout ? " has-cutout" : ""}`}
      data-state={!online ? (device.present ? "detected" : "offline") : device.full ? "full" : device.charging ? "charging" : isLow(device) ? "low" : "normal"}
      style={{
        "--device-accent": accent,
        animationDelay: `${index * 55}ms`,
        ...(imageStyle ?? {}),
      } as CSSProperties}
    >
      <div className="device-card-top">
        <BrandLogo
          brand={device.brand}
          kind={device.kind}
          size={20}
          logo={logo}
          catalogLogo={device.catalogLogo}
          onPick={onPickLogo}
          onClear={onClearLogo}
          pickLabel={pickLogoLabel}
          clearLabel={clearLogoLabel}
        />
        <div className="device-identity">
          <p className="device-maker">{makerLabel}</p>
          <h3
            id={nameId}
            className="device-name"
            title={identityHint ? `${displayName} · ${identityHint}` : displayName}
          >
            {displayName}
          </h3>
          <span
            className="device-status"
            title={!online && device.present ? (device.error ?? undefined) : undefined}
          >
            <span
              className="device-status-dot"
            />
            {online ? (device.transport ? <TransportIcon transport={device.transport} /> : detectedLabel) : device.present ? detectedLabel : offlineLabel}
            {online && device.firmware ? (
              <span className="device-firmware" title={`${firmwareLabel ?? "Firmware"} ${device.firmware}`}>
                FW {device.firmware}
              </span>
            ) : null}
            {online ? <TrustBadge trust={device.trust} quiet /> : null}
          </span>
        </div>
        <DeviceArtwork
          kind={device.kind}
          image={device.image}
          catalogImage={device.catalogImage}
          photo={image}
          accent={accent}
          title={displayName}
          onClick={online ? onOpenSettings : undefined}
          clickLabel={settingsLabel}
        />
      </div>

      <div className="device-level">
        <div className="device-level-main">
          <span className="device-level-caption">{batteryLevelLabel}</span>
          <div className="device-battery-reading">
            <BatteryGlyph
              percent={percent}
              online={online}
              charging={device.charging && !device.full}
              label={batteryLevelLabel}
              color={color}
            />
            <span
              className={`device-number${isEstimated(device) ? " is-estimate" : ""}`}
              style={{ color: online ? color : undefined }}
              title={isEstimated(device) && device.percentRange ? `${device.percentRange[0]}–${device.percentRange[1]}%` : undefined}
            >
              {online && percent !== null ? levelNumber(device) : "—"}
              {online && percent !== null ? <small>%</small> : null}
            </span>
          </div>
        </div>
        {online && device.unverified ? (
          <span
            title={unverifiedHint}
            className="device-state-pill is-warning"
          >
            {unverifiedLabel}
          </span>
        ) : online && (device.full || device.charging) ? (
          <span className="device-state-pill" style={{ color }}>
            {device.full ? <FullMark color={color} title={fullLabel} /> : <ChargingBolt color={color} title={chargingLabel} />}
            {device.full ? fullLabel : chargingLabel}
          </span>
        ) : isLow(device) ? (
          <span className="device-state-pill is-low">{lowBatteryLabel}</span>
        ) : (
          <span className="device-state-pill is-neutral">
            {online && percent !== null
              ? healthyLabel
              : online && device.mouseConfig
                ? noBatteryLabel ?? detectedLabel
                : device.present
                  ? detectedLabel
                  : offlineLabel}
          </span>
        )}
      </div>

      {/* Kept for every device that reads a level, even before there is a
          line or an estimate to put in it: the row coming and going between
          polls made the whole card change height. */}
      {(history && history.length > 1) || remainingText || (online && percent !== null) ? (
        <div className="device-trend">
          {history && history.length > 1 ? (
            <BatterySparkline samples={history} days={7} color={online ? color : "currentColor"} label={trendLabel ?? ""} />
          ) : (
            <span className="battery-sparkline" aria-hidden="true" />
          )}
          {remainingText ? <span className="device-remaining">{remainingText}</span> : null}
        </div>
      ) : null}

      <div className="device-meta">
        {online && sensorLabel ? (
          onOpenSettings ? (
            <button
              type="button"
              className="device-sensor is-button"
              title={sensorTitle ? `${settingsLabel} · ${sensorTitle}` : settingsLabel}
              onClick={onOpenSettings}
            >
              {sensorLabel}
            </button>
          ) : (
            <span className="device-sensor" title={sensorTitle}>
              {sensorLabel}
            </span>
          )
        ) : null}
        <p
          className="device-time"
          title={fullAt ? `${fullAtLabel} ${fullAt}` : undefined}
        >
          {updatedLabel} · {timeLabel}
          {fullAt ? ` · ${fullAt}` : ""}
        </p>
        <button type="button" className="device-stats-button" onClick={onOpenStats}>
          {statsLabel}
        </button>
        {onPickImage ? (
          <span className="device-image-actions">
            <button
              type="button"
              onClick={() => onPickImage(frame.current)}
              title={pickImageLabel}
              aria-label={pickImageLabel}
              className="device-image-button"
            >
              <ImageIcon />
            </button>
            {colours && colours.length > 1 && onPickColour ? (
              <span className="device-colour-anchor" ref={colourAnchor}>
                <button
                  ref={colourButton}
                  type="button"
                  aria-haspopup="menu"
                  onClick={() => setColourMenu((open) => !open)}
                  title={colourLabel}
                  aria-label={colourLabel}
                  aria-expanded={colourMenu}
                  className="device-image-button"
                >
                  <PaletteIcon />
                </button>
                {colourMenu ? (
                  <span
                    className="device-colour-menu"
                    role="menu"
                    aria-label={colourLabel}
                    onKeyDown={(event) => {
                      const items = [...event.currentTarget.querySelectorAll<HTMLElement>('[role="menuitem"]')];
                      const at = items.indexOf(document.activeElement as HTMLElement);
                      const step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[event.key];
                      if (step === undefined || items.length === 0) return;
                      event.preventDefault();
                      items[(at + step + items.length) % items.length].focus();
                    }}
                  >
                    {colours.map((colour) => (
                      <button
                        key={colour.name}
                        type="button"
                        role="menuitem"
                        className="device-colour-option"
                        title={colour.name}
                        onClick={() => {
                          setColourMenu(false);
                          onPickColour(colour);
                        }}
                      >
                        <img src={colour.image} alt="" draggable={false} />
                        <span>{colour.name}</span>
                      </button>
                    ))}
                  </span>
                ) : null}
              </span>
            ) : null}
            {image ? (
              <button
                type="button"
                onClick={onClearImage}
                title={clearImageLabel}
                aria-label={clearImageLabel}
                className="device-image-button"
              >
                ✕
              </button>
            ) : null}
          </span>
        ) : null}
        {onTogglePin ? (
          <button
            type="button"
            onClick={onTogglePin}
            title={pinned ? unpinLabel : pinLabel}
            aria-label={`${pinned ? unpinLabel : pinLabel}: ${displayName}`}
            aria-pressed={pinned}
            className={`device-image-button${pinned ? " is-on" : ""}`}
          >
            <svg viewBox="0 0 24 24" className="h-3.5 w-3.5" fill={pinned ? "currentColor" : "none"} stroke="currentColor" strokeWidth={1.8} strokeLinecap="round" strokeLinejoin="round" aria-hidden>
              <path d="M9 3.5h6l-1 6 3.5 3.5h-11L10 9.5zM12 13v7.5" />
            </svg>
          </button>
        ) : null}
        {onHide ? (
          <button
            type="button"
            onClick={onHide}
            title={hideLabel}
            aria-label={`${hideLabel}: ${displayName}`}
            className="device-image-button"
          >
            <svg viewBox="0 0 24 24" className="h-3.5 w-3.5" fill="none" stroke="currentColor" strokeWidth={1.8} strokeLinecap="round" strokeLinejoin="round" aria-hidden>
              <path d="M3 3l18 18M10.6 5.2A9.8 9.8 0 0 1 12 5c5 0 8.5 4.4 9.5 7a13 13 0 0 1-2.6 3.7M6.5 6.6C4.4 8 3 10 2.5 12c1 2.6 4.5 7 9.5 7 1.8 0 3.4-.5 4.8-1.4M9.9 9.9a3 3 0 0 0 4.2 4.2" />
            </svg>
          </button>
        ) : null}
        {onForget ? (
          <button
            type="button"
            onClick={onForget}
            title={forgetLabel}
            aria-label={forgetLabel}
            className="device-image-button"
          >
            <svg viewBox="0 0 24 24" className="h-3.5 w-3.5" fill="none" stroke="currentColor" strokeWidth={1.8} strokeLinecap="round" strokeLinejoin="round">
              <path d="M4 7h16M9 7V4.5h6V7M6.5 7l1 13h9l1-13M10 11v5M14 11v5" />
            </svg>
          </button>
        ) : null}
      </div>
    </article>
  );
}
