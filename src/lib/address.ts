// Copyright (c) 2026 AxthrowA. All rights reserved.

/** A host on this PC or this network: the window's copy of `private_host` in
 *  `src-tauri/src/net.rs`. `URL` has already lower-cased it and written any
 *  spelling of an IPv4 address as four decimal parts. */
function privateHost(host: string): boolean {
  if (/^\d+\.\d+\.\d+\.\d+$/.test(host)) {
    const [a, b] = host.split(".").map(Number);
    return a === 127 || a === 10 || (a === 192 && b === 168) || (a === 172 && b >= 16 && b <= 31) || (a === 169 && b === 254);
  }
  if (host.startsWith("[")) {
    const first = parseInt(host.slice(1), 16);
    return host === "[::1]" || (first & 0xfe00) === 0xfc00 || (first & 0xffc0) === 0xfe80;
  }
  // "nas" is looked up on this network, "nas." only on the internet.
  if (!host.includes(".")) return true;
  const name = host.replace(/\.$/, "");
  return name === "localhost" || [".local", ".lan", ".home.arpa", ".internal"].some((suffix) => name.endsWith(suffix));
}

/**
 * Whether an address would send its contents unencrypted over the internet:
 * `http://` to anything that is not this PC or the home network. A webhook
 * address or an ntfy topic is a password, so nothing is sent there and
 * Settings says so.
 */
export function plainHttpRemote(url: string): boolean {
  let parsed: URL;
  try {
    parsed = new URL(url.trim());
  } catch {
    return false;
  }
  return parsed.protocol === "http:" && !privateHost(parsed.hostname);
}

/** Whether nothing is ever sent to an address: the window's copy of
 *  `valid_url` in `src-tauri/src/webhook.rs`. An empty field is not refused. */
export function addressRefused(url: string): boolean {
  const text = url.trim();
  if (!text) return false;
  let parsed: URL;
  try {
    parsed = new URL(text);
  } catch {
    return true;
  }
  const known = parsed.protocol === "https:" || parsed.protocol === "http:";
  return !known || !!parsed.username || !!parsed.password || /\s/.test(text) || text.length > 500 || plainHttpRemote(text);
}
