import { useRef } from "react";
import type { DeviceReading } from "../lib/bridge";
import { BrandLogo, brandAccent } from "./BrandLogo";
import { levelColor } from "./BatteryRing";
import { DeviceArtwork } from "./DeviceArtwork";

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

  const barWidth = online && percent !== null ? Math.max(0, Math.min(100, percent)) : 0;

  return (
    <article
      ref={frame}
      className="device-card card-enter group rounded-2xl border border-white/10 bg-ink-850/75 p-3.5 backdrop-blur-sm transition hover:border-white/18"
      style={{
        animationDelay: `${index * 55}ms`,
        boxShadow: online ? `inset 0 0 0 1px ${accent}18` : undefined,
        // The veil is what keeps the reading legible on top of a picture, and
        // it deepens downwards where the number and the bar sit.
        ...(image
          ? {
              backgroundImage:
                "linear-gradient(180deg," +
                " color-mix(in srgb, var(--color-ink-850) 55%, transparent)," +
                " color-mix(in srgb, var(--color-ink-850) 84%, transparent))," +
                `url(${image})`,
              backgroundSize: "cover",
              backgroundPosition: "center",
            }
          : null),
      }}
    >
      <div className="device-card-top mb-3 flex items-start gap-3">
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
        <div className="min-w-0 flex-1">
          <h3
            className="device-name truncate text-sm font-semibold text-neutral-100"
            title={identityHint ? `${displayName} · ${identityHint}` : displayName}
          >
            {displayName}
          </h3>
          <p className="device-maker mt-0.5 truncate text-[11px] text-neutral-500">{makerLabel}</p>
          <span
            className={`device-status mt-1 inline-flex items-center gap-1.5 text-[11px] font-medium ${
              online ? "text-neutral-300" : device.present ? "text-amber-400/90" : "text-neutral-500"
            }`}
            title={!online && device.present ? (device.error ?? undefined) : undefined}
          >
            <span
              className={`h-1.5 w-1.5 rounded-full ${online || device.present ? "pulse-dot" : ""}`}
              style={{
                backgroundColor: online ? accent : device.present ? "#f59e0b" : "#4b5563",
              }}
            />
            {online ? device.transport || "OK" : device.present ? detectedLabel : offlineLabel}
          </span>
        </div>
        <DeviceArtwork
          kind={device.kind}
          image={device.image}
          catalogImage={device.catalogImage}
          accent={accent}
          title={displayName}
        />
      </div>

      <div className="device-level mb-2 flex items-end justify-between">
        <div className="flex items-start">
          <span
            className="text-3xl leading-none font-semibold tabular-nums tracking-tight"
            style={{ color: `var(${online ? "--bh-text-strong" : "--bh-text-dim"})` }}
          >
            {online && percent !== null ? percent : "—"}
          </span>
          <span className="mt-1 ml-1 text-sm font-medium text-neutral-500">%</span>
          {online && device.full ? (
            <FullMark color={color} title={fullLabel} />
          ) : online && device.charging ? (
            <ChargingBolt color={color} title={chargingLabel} />
          ) : null}
        </div>
        {online && device.unverified ? (
          <span
            title={unverifiedHint}
            className="rounded-md border border-amber-400/30 bg-amber-400/10 px-1.5 py-0.5 text-[10px] font-medium text-amber-300/90"
          >
            {unverifiedLabel}
          </span>
        ) : online && (device.full || device.charging) ? (
          <span className="text-xs font-medium" style={{ color }}>
            {device.full ? fullLabel : chargingLabel}
          </span>
        ) : null}
      </div>

      <div className="device-progress h-1.5 overflow-hidden rounded-full" style={{ backgroundColor: "var(--bh-track)" }}>
        <div
          className="h-full rounded-full transition-[width,background-color] duration-700 ease-out"
          style={{ width: `${barWidth}%`, backgroundColor: color }}
        />
      </div>

      <div className="device-meta mt-2 flex items-center justify-between gap-2">
        <p className="device-time text-[10px] tabular-nums text-neutral-600">{timeLabel}</p>
        {onPickImage ? (
          <span className="flex gap-1 opacity-0 transition group-hover:opacity-100">
            <button
              type="button"
              onClick={() => onPickImage(frame.current)}
              title={pickImageLabel}
              aria-label={pickImageLabel}
              className="grid h-5 w-5 place-items-center rounded text-neutral-500 transition hover:bg-white/10 hover:text-neutral-200"
            >
              <ImageIcon />
            </button>
            {image ? (
              <button
                type="button"
                onClick={onClearImage}
                title={clearImageLabel}
                aria-label={clearImageLabel}
                className="grid h-5 w-5 place-items-center rounded text-[11px] leading-none text-neutral-500 transition hover:bg-white/10 hover:text-red-300"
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
