// Copyright (c) 2026 AxthrowA. All rights reserved.
import { useRef } from "react";
import type { CSSProperties } from "react";
import type { DeviceReading } from "../lib/bridge";
import { keepsCardBackground } from "../lib/images";
import { BrandLogo, brandAccent } from "./BrandLogo";
import { levelColor } from "./BatteryRing";
import { DeviceArtwork } from "./DeviceArtwork";
import { BatteryGlyph } from "./BatteryGlyph";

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
  device: DeviceReading;
  index: number;
  chargingLabel: string;
  fullLabel: string;
  offlineLabel: string;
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
  batteryLevelLabel: string;
  updatedLabel: string;
  lowBatteryLabel: string;
  healthyLabel: string;
  fullAtLabel: string;
  usedChargeLabel: string;
  currentRuntimeLabel: string;
  previousRuntimeLabel: string;
  dayShortLabel: string;
  hourShortLabel: string;
  minuteShortLabel: string;
  statsLabel: string;
  onOpenStats: () => void;
}

function durationLabel(ms: number, day: string, hour: string, minute: string) {
  const totalMinutes = Math.max(0, Math.floor(ms / 60_000));
  const days = Math.floor(totalMinutes / 1_440);
  const hours = Math.floor((totalMinutes % 1_440) / 60);
  const minutes = totalMinutes % 60;
  if (days > 0) return hours > 0 ? `${days}${day} ${hours}${hour}` : `${days}${day}`;
  if (hours > 0) return minutes > 0 ? `${hours}${hour} ${minutes}${minute}` : `${hours}${hour}`;
  return `${minutes}${minute}`;
}

export function DeviceCard({
  device,
  index,
  chargingLabel,
  fullLabel,
  offlineLabel,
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
  batteryLevelLabel,
  updatedLabel,
  lowBatteryLabel,
  healthyLabel,
  fullAtLabel,
  usedChargeLabel,
  currentRuntimeLabel,
  previousRuntimeLabel,
  dayShortLabel,
  hourShortLabel,
  minuteShortLabel,
  statsLabel,
  onOpenStats,
}: DeviceCardProps) {
  const frame = useRef<HTMLElement>(null);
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
    ? new Date(device.updatedAtMs).toLocaleTimeString(locale === "tr" ? "tr-TR" : "en-US", {
        hour: "2-digit",
        minute: "2-digit",
        second: "2-digit",
      })
    : "--:--:--";
  const fullAt = device.fullChargedAtMs
    ? new Date(device.fullChargedAtMs).toLocaleString(locale === "tr" ? "tr-TR" : "en-US", {
        day: "2-digit",
        month: "2-digit",
        year: "numeric",
        hour: "2-digit",
        minute: "2-digit",
      })
    : null;
  const runtime = device.batteryRuntimeMs ?? null;
  const runtimeTitle = device.batteryRuntimeComplete ? previousRuntimeLabel : currentRuntimeLabel;
  const consumed = device.consumedPercent ?? null;
  const previousConsumed = device.previousConsumedPercent ?? null;
  const formatDuration = (ms: number) => durationLabel(ms, dayShortLabel, hourShortLabel, minuteShortLabel);
  const cutout = keepsCardBackground(image);
  const imageStyle: CSSProperties | null = !image
    ? null
    : cutout
      ? {
          backgroundImage: `url(${image})`,
          backgroundRepeat: "no-repeat",
          backgroundPosition: "center",
          backgroundSize: "contain",
        }
      : {
          backgroundImage:
            "linear-gradient(180deg," +
            " color-mix(in srgb, var(--color-ink-850) 28%, transparent)," +
            " color-mix(in srgb, var(--color-ink-850) 72%, transparent))," +
            `url(${image})`,
          backgroundSize: "cover",
          backgroundPosition: "center",
        };
  const previousSummary = device.previousBatteryRuntimeMs
    ? `${previousRuntimeLabel} ${formatDuration(device.previousBatteryRuntimeMs)}${
        previousConsumed ? ` · ${previousConsumed}%` : ""
      }`
    : null;

  return (
    <article
      ref={frame}
      className="device-card card-enter group"
      data-state={!online ? "detected" : device.full ? "full" : device.charging ? "charging" : percent !== null && percent <= 20 ? "low" : "normal"}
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
            {online ? device.transport || detectedLabel : device.present ? detectedLabel : offlineLabel}
          </span>
        </div>
        <DeviceArtwork
          kind={device.kind}
          image={device.image}
          catalogImage={device.catalogImage}
          photo={image}
          accent={accent}
          title={displayName}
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
            <span className="device-number" style={{ color: online ? color : undefined }}>
              {online && percent !== null ? percent : "—"}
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
        ) : online && percent !== null && percent <= 20 ? (
          <span className="device-state-pill is-low">{lowBatteryLabel}</span>
        ) : <span className="device-state-pill is-neutral">{online && percent !== null ? healthyLabel : detectedLabel}</span>}
      </div>

      {fullAt ? (
        <div className="device-charge-history">
          <span><strong>{fullAtLabel}</strong> {fullAt}</span>
          {consumed !== null && consumed > 0 ? (
            <span><strong>{usedChargeLabel}</strong> {consumed}%</span>
          ) : null}
          {runtime !== null && runtime >= 60_000 ? (
            <span>
              <strong>{runtimeTitle}</strong> {formatDuration(runtime)}
              {!device.batteryRuntimeComplete && previousSummary ? (
                <small title={previousRuntimeLabel}>{` · ${previousSummary}`}</small>
              ) : null}
            </span>
          ) : !device.batteryRuntimeComplete && previousSummary ? (
            <span>{previousSummary}</span>
          ) : null}
        </div>
      ) : null}

      <div className="device-meta">
        <p className="device-time">{updatedLabel} · {timeLabel}</p>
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
      </div>
    </article>
  );
}
