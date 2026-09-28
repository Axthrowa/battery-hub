// Copyright (c) 2026 AxthrowA. All rights reserved.
interface BatteryGlyphProps {
  percent: number | null;
  online: boolean;
  charging: boolean;
  label: string;
  color: string;
}

export function BatteryGlyph({ percent, online, charging, label, color }: BatteryGlyphProps) {
  const known = online && percent !== null;
  const value = known ? Math.max(0, Math.min(100, percent)) : 0;

  return (
    <svg
      className="battery-glyph"
      viewBox="0 0 80 44"
      role="img"
      aria-label={`${label}: ${known ? `${value}%` : "—"}`}
    >
      <rect className="battery-glyph-shell" x="1.5" y="3.5" width="69" height="37" rx="9" />
      <path className="battery-glyph-terminal" d="M73 15h3a3 3 0 0 1 3 3v8a3 3 0 0 1-3 3h-3z" />
      <rect className="battery-glyph-track" x="6" y="8" width="60" height="28" rx="5" />
      {known && value > 0 ? (
        <rect x="6" y="8" width={60 * value / 100} height="28" rx="5" fill={color} />
      ) : null}
      {charging && known ? (
        <path className="battery-glyph-bolt" d="m39 11-9 13h7l-2 10 12-15h-8z" />
      ) : null}
      {!known ? <path className="battery-glyph-unknown" d="M31 22h15" /> : null}
    </svg>
  );
}
