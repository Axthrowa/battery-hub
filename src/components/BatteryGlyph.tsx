// Copyright (c) 2026 AxthrowA. All rights reserved.
import type { CSSProperties } from "react";
import icon from "../../src-tauri/icons/128x128.png";
import { levelTone } from "../lib/batteryLevel";

interface BatteryGlyphProps {
  percent: number | null;
  online: boolean;
  charging: boolean;
  label: string;
}

/** The mini HUD's battery: the app icon on its side, coloured up to the level. */
export function BatteryGlyph({ percent, online, charging, label }: BatteryGlyphProps) {
  const level = online && percent !== null ? Math.max(0, Math.min(100, percent)) : null;
  const moving = charging && level !== null;
  return (
    <span
      className="battery-glyph"
      role="img"
      aria-label={`${label}: ${level === null ? "—" : `${level}%`}`}
      data-tone={level === null ? undefined : levelTone(level)}
      data-charging={moving ? "" : undefined}
      // A nearly full battery climbs from 60%, or nothing would be seen to move (`charge_frame` in hud_art.rs).
      style={{ "--level": level ?? 0, "--from": Math.min(level ?? 0, 60) } as CSSProperties}
    >
      <img className="is-empty" src={icon} alt="" />
      {level === null ? null : (
        <span className="battery-glyph-level">
          <img className="is-fill" src={icon} alt="" />
          <img className="is-bolt" src={icon} alt="" />
        </span>
      )}
      {moving ? (
        <>
          <img className="is-bolt" src={icon} alt="" />
          <img className="is-bolt is-dark" src={icon} alt="" />
          <i />
        </>
      ) : null}
    </span>
  );
}
