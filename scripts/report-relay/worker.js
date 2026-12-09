// Copyright (c) 2026 AxthrowA. All rights reserved.
//
// Battery Hub device-report relay (Cloudflare Worker).
//
// The app used to carry the developer's Discord webhook inside its binary, and
// anything inside a binary is public: whoever has the exe has the webhook. The
// app now posts here instead, and only this Worker knows the webhook, kept as
// the `DISCORD_WEBHOOK` secret. What reaches Discord is decided here, not by
// the caller: the message text is built from the report, every mention is
// switched off, and a request that is not a Battery Hub device report of a
// sensible size is refused before Discord is asked anything.

/** Largest report accepted. Real reports are a few hundred KB at most. */
export const MAX_BYTES = 1024 * 1024;
/** More entries than any real PC has; a guard against padding, not a quota. */
export const MAX_SEEN = 64;
export const MAX_HID = 512;
/** How many devices the message lists before "…". */
const SUMMARY_LINES = 12;
const VERSION = /^\d{1,3}\.\d{1,3}\.\d{1,4}$/;

function json(status, body) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json; charset=utf-8" },
  });
}

/** Device names come from hardware and users; they must not format the message. */
export function plain(value, max = 60) {
  return String(value ?? "")
    .replace(/[\u0000-\u001f\u007f]/g, " ")
    .replace(/[`*_~|>@#[\]()<\\]/g, "")
    .replace(/\s+/g, " ")
    .trim()
    .slice(0, max);
}

function hex4(value) {
  const number = Number(value);
  return Number.isInteger(number) && number >= 0 && number <= 0xffff
    ? number.toString(16).padStart(4, "0")
    : "????";
}

const HEX4 = /^[0-9a-f]{4}$/;

/** Why a learned device is not one, or `null`. Every field has a fixed shape. */
export function invalidLearned(device) {
  if (!device || typeof device !== "object" || Array.isArray(device)) return "no device";
  const int = (v, lo, hi) => Number.isInteger(v) && v >= lo && v <= hi;
  if (typeof device.name !== "string" || !device.name.trim() || device.name.length > 64) return "bad name";
  if (!HEX4.test(device.vendorId) || !HEX4.test(device.productId) || !HEX4.test(device.usagePage)) return "bad ids";
  if (device.usage != null && !HEX4.test(device.usage)) return "bad usage";
  if (device.interface != null && !int(device.interface, -1, 32)) return "bad interface";
  if (!int(device.reportId, 0, 255) || !int(device.byteOffset, 0, 64) || !int(device.maxValue, 0, 255)) {
    return "bad location";
  }
  const allowed = new Set(["name", "vendorId", "productId", "usagePage", "usage", "interface", "reportId", "byteOffset", "maxValue"]);
  if (Object.keys(device).some((key) => !allowed.has(key))) return "unexpected field";
  return null;
}

/** Why a body is not a device report or a learned device, or `null`. */
export function invalidReason(report, headerVersion) {
  if (!report || typeof report !== "object" || Array.isArray(report)) return "not an object";
  if (report.kind === "battery-hub-learned-device") {
    // `sender` is set here, never by the client: it is what makes records independent.
    const top = new Set(["kind", "format", "appVersion", "device"]);
    if (Object.keys(report).some((key) => !top.has(key))) return "unexpected field";
    if (report.format !== 1) return "unknown format";
    if (typeof report.appVersion !== "string" || !VERSION.test(report.appVersion)) return "bad version";
    if (headerVersion !== report.appVersion) return "version header mismatch";
    return invalidLearned(report.device);
  }
  if (report.kind !== "battery-hub-device-report") return "wrong kind";
  if (report.format !== 1) return "unknown format";
  if (typeof report.appVersion !== "string" || !VERSION.test(report.appVersion)) {
    return "bad version";
  }
  if (headerVersion !== report.appVersion) return "version header mismatch";
  if (!Array.isArray(report.seen) || report.seen.length > MAX_SEEN) return "bad device list";
  if (!Array.isArray(report.hid) || report.hid.length > MAX_HID) return "bad hid list";
  if (!report.seen.every((device) => device && typeof device === "object")) return "bad device";
  return null;
}

export function summary(report) {
  if (report.kind === "battery-hub-learned-device") {
    const d = report.device;
    return (
      `Battery Hub ${report.appVersion} learned device: ${plain(d.name)} (${d.vendorId}:${d.productId})\n` +
      `usage page ${d.usagePage}, report ${d.reportId}, byte ${d.byteOffset}, max ${d.maxValue}` +
      (report.sender ? `, sender ${report.sender}` : "")
    );
  }
  const lines = report.seen.slice(0, SUMMARY_LINES).map((device) => {
    const name = plain(device.model || device.product || "device");
    const brand = plain(device.brandLabel, 24);
    const level =
      device.ok && Number.isInteger(device.percent) ? `${device.percent}%` : device.present ? "—" : "offline";
    return `• ${brand} ${name} (${hex4(device.vendorId)}:${hex4(device.productId)}) ${level}`;
  });
  if (report.seen.length > SUMMARY_LINES) lines.push("…");
  if (lines.length === 0) lines.push("(no devices seen yet)");
  return `Battery Hub ${report.appVersion} device report\n${lines.join("\n")}`;
}

/**
 * The secret as a Discord webhook address, or `null` when it is not one.
 * A secret pasted with a stray space, or not pasted at all, otherwise only
 * shows up as an exception on the first real report.
 */
export function webhookUrl(raw) {
  return webhookProblem(raw) ? null : parsedWebhook(raw).href;
}

function parsedWebhook(raw) {
  // Quotes come along when the address is pasted from a quoted command line.
  const value = typeof raw === "string" ? raw.trim().replace(/^["'<]+|["'>]+$/g, "").trim() : "";
  try {
    return new URL(value);
  } catch {
    return null;
  }
}

/**
 * Why the secret is not a webhook address, or `null`. Names the part that is
 * wrong and nothing of the value, so the answer can be shown to anyone.
 */
export function webhookProblem(raw) {
  if (typeof raw !== "string" || !raw.trim()) return "DISCORD_WEBHOOK is not set";
  const url = parsedWebhook(raw);
  if (!url) return "DISCORD_WEBHOOK is not an address";
  if (url.protocol !== "https:") return "DISCORD_WEBHOOK is not https";
  if (!/^(?:canary\.|ptb\.)?discord(?:app)?\.com$/.test(url.hostname)) return "DISCORD_WEBHOOK is not a discord.com address";
  if (!/^\/api\/(?:v\d+\/)?webhooks\/\d+\/[\w-]+\/?$/.test(url.pathname)) {
    return "DISCORD_WEBHOOK is not a webhook (expected /api/webhooks/<id>/<token>)";
  }
  return null;
}

async function forward(webhook, report, text) {
  const form = new FormData();
  form.append(
    "payload_json",
    JSON.stringify({ content: summary(report), allowed_mentions: { parse: [] } }),
  );
  const kind = report.kind === "battery-hub-learned-device" ? "learned-device" : "device-report";
  form.append(
    "files[0]",
    new Blob([text], { type: "application/json" }),
    `battery-hub-${kind}-${Math.floor(Date.now() / 1000)}.json`,
  );
  return fetch(webhook, { method: "POST", body: form });
}

/**
 * A tag that is the same for every record from one address and tells nothing
 * about the address: the first 6 bytes of HMAC-SHA256(salt, ip). Without the
 * salt (a Worker secret) it cannot be reversed by trying every IPv4 address.
 * `build-locations.py` counts distinct tags, so one person sharing the same
 * device three times is still one record.
 */
export async function senderTag(salt, ip) {
  const bytes = (text) => new TextEncoder().encode(text);
  const key = await crypto.subtle.importKey("raw", bytes(salt), { name: "HMAC", hash: "SHA-256" }, false, ["sign"]);
  const mac = new Uint8Array(await crypto.subtle.sign("HMAC", key, bytes(ip)));
  return [...mac.slice(0, 6)].map((byte) => byte.toString(16).padStart(2, "0")).join("");
}

/** One request per client a minute, and a ceiling for everyone together. */
async function limited(env, ip) {
  for (const [limiter, key] of [
    [env.REPORT_LIMITER, ip],
    [env.GLOBAL_LIMITER, "global"],
  ]) {
    if (!limiter) continue;
    const { success } = await limiter.limit({ key });
    if (!success) return true;
  }
  return false;
}

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    if (url.pathname !== "/report") return json(404, { error: "not found" });
    if (request.method !== "POST") return json(405, { error: "method not allowed" });
    const webhook = webhookUrl(env.DISCORD_WEBHOOK);
    if (!webhook) return json(503, { error: "relay not configured", reason: webhookProblem(env.DISCORD_WEBHOOK) });

    const type = request.headers.get("content-type") ?? "";
    if (!type.toLowerCase().startsWith("application/json")) {
      return json(415, { error: "json only" });
    }
    if (!(request.headers.get("user-agent") ?? "").startsWith("BatteryHub/")) {
      return json(403, { error: "unknown client" });
    }
    // The header is checked first so an honest client is told at once, but it
    // can lie: the body is measured again once read.
    const declared = Number(request.headers.get("content-length") ?? "0");
    if (declared > MAX_BYTES) return json(413, { error: "report too large" });

    const ip = request.headers.get("cf-connecting-ip") ?? "unknown";
    if (await limited(env, ip)) return json(429, { error: "too many reports" });

    const buffer = await request.arrayBuffer();
    if (buffer.byteLength > MAX_BYTES) return json(413, { error: "report too large" });
    const text = new TextDecoder().decode(buffer);
    let report;
    try {
      report = JSON.parse(text);
    } catch {
      return json(400, { error: "invalid json" });
    }
    const reason = invalidReason(report, request.headers.get("x-battery-hub-version"));
    if (reason) return json(400, { error: reason });

    if (report.kind === "battery-hub-learned-device" && env.SENDER_SALT) {
      report = { ...report, sender: await senderTag(env.SENDER_SALT, ip) };
    }

    let answer;
    try {
      answer = await forward(webhook, report, JSON.stringify(report, null, 2));
    } catch {
      return json(502, { error: "upstream unreachable" });
    }
    if (!answer.ok) return json(502, { error: `upstream ${answer.status}` });
    return json(200, { ok: true });
  },
};
