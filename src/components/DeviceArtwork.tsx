// Copyright (c) 2026 AxthrowA. All rights reserved.
import { useEffect, useState } from "react";
import type { DeviceKind } from "../lib/bridge";
import { keepsCardBackground } from "../lib/images";

interface DeviceArtworkProps {
  kind: DeviceKind;
  image: string | null;
  catalogImage?: string | null;
  /** A picture saved for this card. It stands in for the type silhouette. */
  photo?: string | null;
  accent: string;
  title: string;
  /** Makes the artwork a button (the mouse settings dialog). */
  onClick?: () => void;
  clickLabel?: string;
}

function DeviceSilhouette({ kind }: { kind: DeviceKind }) {
  const shared = {
    fill: "none",
    stroke: "currentColor",
    strokeLinecap: "round" as const,
    strokeLinejoin: "round" as const,
  };

  switch (kind) {
    case "keyboard":
      return (
        <svg viewBox="0 0 72 52" aria-hidden>
          <g {...shared} strokeWidth="2">
            <path d="M9 13.5h54a5 5 0 0 1 5 5v19a5 5 0 0 1-5 5H9a5 5 0 0 1-5-5v-19a5 5 0 0 1 5-5Z" />
            <path d="M10 21h5m5 0h5m5 0h5m5 0h5m5 0h5m5 0h5M10 28h7m5 0h5m5 0h5m5 0h5m5 0h10M10 35h8m5 0h27m5 0h7" opacity=".82" />
          </g>
        </svg>
      );
    case "mouse":
      return (
        <svg viewBox="0 0 72 52" aria-hidden>
          <g {...shared} strokeWidth="2.2">
            <path d="M24 26c0-12 4.8-20 12-20s12 8 12 20v4c0 10-4.8 16-12 16s-12-6-12-16v-4Z" />
            <path d="M36 6v14m-12 5h24" opacity=".78" />
            <rect x="33.8" y="11" width="4.4" height="8" rx="2.2" />
          </g>
        </svg>
      );
    case "headset":
      return (
        <svg viewBox="0 0 72 52" aria-hidden>
          <g {...shared} strokeWidth="2.4">
            <path d="M15 31v-7C15 12.4 24.4 3 36 3s21 9.4 21 21v7" />
            <path d="M18 27h5a4 4 0 0 1 4 4v12a4 4 0 0 1-4 4h-3a6 6 0 0 1-6-6v-10a4 4 0 0 1 4-4Zm36 0h-5a4 4 0 0 0-4 4v12a4 4 0 0 0 4 4h3a6 6 0 0 0 6-6v-10a4 4 0 0 0-4-4Z" />
            <path d="M45 43c-2.5 3-5.5 4-9 4" opacity=".8" />
          </g>
        </svg>
      );
    case "speaker":
      return (
        <svg viewBox="0 0 72 52" aria-hidden>
          <g {...shared} strokeWidth="2.2">
            <rect x="10" y="13" width="52" height="30" rx="9" />
            <circle cx="27" cy="28" r="8" />
            <circle cx="47" cy="28" r="8" />
            <circle cx="27" cy="28" r="2.5" opacity=".65" />
            <circle cx="47" cy="28" r="2.5" opacity=".65" />
            <path d="M14 8h44" opacity=".55" />
          </g>
        </svg>
      );
    case "gamepad":
      return (
        <svg viewBox="0 0 72 52" aria-hidden>
          <g {...shared} strokeWidth="2.2">
            <path d="M20 15h32c8.5 0 14.5 8.2 12 16.4l-3.1 10.1a6.2 6.2 0 0 1-11.1 1.6L44.5 35h-17l-5.3 8.1a6.2 6.2 0 0 1-11.1-1.6L8 31.4C5.5 23.2 11.5 15 20 15Z" />
            <path d="M21 23v9m-4.5-4.5h9" />
            <circle cx="49" cy="24.5" r="2" fill="currentColor" stroke="none" />
            <circle cx="55" cy="30.5" r="2" fill="currentColor" stroke="none" />
          </g>
        </svg>
      );
    default:
      return (
        <svg viewBox="0 0 72 52" aria-hidden>
          <g {...shared} strokeWidth="2.1">
            <rect x="16" y="8" width="40" height="36" rx="8" />
            <path d="M27 36h18M30 15h12M31 25h10" opacity=".82" />
            <path d="M60 15c3 2.5 4.5 5.8 4.5 10S63 32.5 60 35M12 15c-3 2.5-4.5 5.8-4.5 10S9 32.5 12 35" opacity=".55" />
          </g>
        </svg>
      );
  }
}

/**
 * A saved product picture, then catalog artwork. Windows' thumbnail is only
 * used when the device type itself is unknown — a headset with no battery
 * data should still look like a headset.
 */
export function DeviceArtwork({
  kind,
  image,
  catalogImage,
  photo,
  accent,
  title,
  onClick,
  clickLabel,
}: DeviceArtworkProps) {
  const [failedSources, setFailedSources] = useState<string[]>([]);

  useEffect(() => setFailedSources([]), [catalogImage, image, photo]);
  const windowsThumb = kind === "device" ? image : null;
  // A PNG of the device's own first, then the catalogue cutout: a photo cropped
  // to the wide card is mostly backdrop at this size.
  const ownCutout = keepsCardBackground(photo) ? photo : null;
  const sources = [ownCutout, catalogImage, photo, windowsThumb].filter((source): source is string => !!source);
  const activeImage = sources.find((source) => !failedSources.includes(source));

  const frameClass =
    "device-artwork relative grid h-12 w-16 shrink-0 place-items-center overflow-hidden rounded-xl border border-white/10 bg-black/25 p-1.5";
  const frameStyle = { color: accent, boxShadow: `inset 0 0 22px ${accent}12` };
  const content = (
    <>
      {activeImage ? (
        <img
          src={activeImage}
          alt=""
          className="h-full w-full object-contain drop-shadow-[0_6px_8px_rgba(0,0,0,0.55)]"
          draggable={false}
          onError={() => setFailedSources((previous) => [...previous, activeImage])}
        />
      ) : (
        <span className="h-full w-full opacity-90 [&>svg]:h-full [&>svg]:w-full">
          <DeviceSilhouette kind={kind} />
        </span>
      )}
      <span
        className="pointer-events-none absolute inset-x-2 bottom-0 h-px opacity-60"
        style={{ backgroundColor: accent }}
      />
    </>
  );

  if (onClick) {
    return (
      <button
        type="button"
        className={`${frameClass} is-button`}
        style={frameStyle}
        title={clickLabel ? `${title} · ${clickLabel}` : title}
        aria-label={clickLabel ?? title}
        onClick={onClick}
      >
        {content}
      </button>
    );
  }
  return (
    <span className={frameClass} style={frameStyle} title={title} aria-hidden>
      {content}
    </span>
  );
}
