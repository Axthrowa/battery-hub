// Copyright (c) 2026 AxthrowA. All rights reserved.

type Link = "radio" | "bluetooth" | "usb" | "wifi";

/** Which link a reading's transport names, if any we draw. */
export function transportLink(transport: string): Link | null {
  const t = transport.toLowerCase();
  if (/2[.,]4|wireless usb|dongle|receiver|lightspeed|hyperspeed/.test(t)) return "radio";
  if (/bluetooth|\bble\b/.test(t)) return "bluetooth";
  if (/wi-?fi|wlan/.test(t)) return "wifi";
  if (/usb|wired|cable|kablo/.test(t)) return "usb";
  return null;
}

const PATHS: Record<Link, string> = {
  // A dongle sending waves.
  radio: "M9 14h6v7H9zM10.5 14v-3h3v3M7 8.5a7 7 0 0 1 10 0M9.2 10.7a4 4 0 0 1 5.6 0",
  bluetooth: "M7 7l10 10-5 4V3l5 4L7 17",
  usb: "M12 3v14M12 3l-2.5 3h5zM8 9v3l4 2.5M16 8v2.5l-4 2.5M10 20a2 2 0 1 0 4 0 2 2 0 0 0-4 0",
  wifi: "M2.5 9a14 14 0 0 1 19 0M5.5 12.2a9.5 9.5 0 0 1 13 0M8.6 15.3a5 5 0 0 1 6.8 0M12 19h.01",
};

/**
 * The link a device is on, as an icon: USB, Wi-Fi or Bluetooth by the icon
 * alone (named on hover), a 2.4 GHz receiver by the icon and "2.4 GHz".
 * Anything else is written out as the reader named it.
 */
export function TransportIcon({ transport }: { transport: string }) {
  const link = transportLink(transport);
  if (!link) return <>{transport}</>;
  return (
    <span className="transport" title={transport}>
      <svg
        viewBox="0 0 24 24"
        className="transport-icon"
        fill="none"
        stroke="currentColor"
        strokeWidth={1.8}
        strokeLinecap="round"
        strokeLinejoin="round"
        aria-label={transport}
        role="img"
      >
        <path d={PATHS[link]} />
      </svg>
      {link === "radio" ? <span>2.4 GHz</span> : null}
    </span>
  );
}
