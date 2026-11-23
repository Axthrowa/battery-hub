// Copyright (c) 2026 AxthrowA. All rights reserved.

/**
 * Whether an address sends its contents unencrypted over the internet:
 * `http://` to anything that is not this PC or the home network. A webhook
 * address or an ntfy topic is a password, so Settings warns about it.
 */
export function plainHttpRemote(url: string): boolean {
  const match = /^http:\/\/([^/?#]*)/i.exec(url.trim());
  if (!match) return false;
  const host = match[1].replace(/^\[|\](:\d+)?$/g, "").replace(/:\d+$/, "").toLowerCase();
  if (host === "localhost" || host === "::1" || host.endsWith(".local") || host.endsWith(".lan")) return false;
  const ip = host.split(".").map(Number);
  if (ip.length === 4 && ip.every((part) => Number.isInteger(part) && part >= 0 && part <= 255)) {
    const [a, b] = ip;
    return !(a === 127 || a === 10 || (a === 192 && b === 168) || (a === 172 && b >= 16 && b <= 31) || (a === 169 && b === 254));
  }
  // A bare name (no dot) is resolved on the local network.
  return host.includes(".");
}
