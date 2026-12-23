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

/**
 * Device names come from hardware and users; they must not format the message,
 * and Discord must find no link or invite in them. The space that breaks one
 * comes last: taking a character out can put the two halves together.
 */
export function plain(value, max = 60) {
  return String(value ?? "")
    .replace(/\p{Cc}/gu, " ")
    .replace(/\p{Cf}/gu, "")
    .replace(/[`*_~|>@#[\]()<\\]/g, "")
    .replace(/\s+/g, " ")
    .replace(/:\/\//g, ": //")
    .replace(/(\.[a-z]+)\//gi, "$1 /")
    .trim()
    .slice(0, max)
    .toWellFormed();
}

function hex4(value) {
  const number = Number(value);
  return Number.isInteger(number) && number >= 0 && number <= 0xffff
    ? number.toString(16).padStart(4, "0")
    : "????";
}

/** A field is not what the app writes there. The message names the field, never its value. */
class Refused extends Error {}

function demand(ok, at) {
  if (!ok) throw new Refused(`bad ${at}`);
}

// Each of these takes a value and where it stands, and returns the copy that
// is forwarded, or throws `Refused`.
const number = (value, at) => {
  demand(Number.isFinite(value), at);
  return value;
};
const boolean = (value, at) => {
  demand(typeof value === "boolean", at);
  return value;
};
/** Cut, not refused, when longer: names come from the hardware. */
const string = (max = 200) => (value, at) => {
  demand(typeof value === "string", at);
  return value.slice(0, max).toWellFormed();
};
/** Cut like a text; more entries than any list the app sends has. */
const list = (item, max = 512) => (value, at) => {
  demand(Array.isArray(value), at);
  return value.slice(0, max).map((entry, i) => item(entry, `${at}[${i}]`));
};
/**
 * Only the fields named here, each one optional or null: what an app newer
 * than this relay adds is dropped, what an older one lacks is not missed.
 */
const object = (fields) => (value, at) => {
  demand(value && typeof value === "object" && !Array.isArray(value), at);
  const known = {};
  for (const [key, check] of Object.entries(fields)) {
    if (value[key] === undefined) continue;
    known[key] = value[key] === null ? null : check(value[key], at ? `${at}.${key}` : key);
  }
  return known;
};
/** Report rate in Hz to [points, ms]. */
const drainByRate = (value, at) => {
  demand(value && typeof value === "object" && !Array.isArray(value), at);
  const rates = Object.entries(value).filter(([rate]) => /^\d{1,5}$/.test(rate)).slice(0, 64);
  return Object.fromEntries(rates.map(([rate, drain]) => [rate, list(number, 2)(drain, `${at}.${rate}`)]));
};

/** Room for an error text of Windows or hidapi. */
const ERROR_TEXT = 500;
/** `MAX_DESCRIPTOR` bytes in devices/report.rs, each written as "FF ". */
const DESCRIPTOR_TEXT = 3 * 4096;

/**
 * `DeviceReading` (devices/reading.rs) without two fields that adding a device
 * does not need: `drainByGame` names programs, and `historyKey` only means
 * something on the PC it comes from.
 */
const SEEN = object({
  brand: string(),
  brandLabel: string(),
  manufacturer: string(),
  model: string(),
  catalogId: string(),
  identityConfidence: string(),
  ok: boolean,
  percent: number,
  percentRange: list(number, 2),
  charging: boolean,
  transport: string(),
  product: string(),
  error: string(ERROR_TEXT),
  present: boolean,
  taught: boolean,
  unverified: boolean,
  confidence: number,
  doubts: list(string()),
  rank: number,
  trust: string(),
  vendorId: number,
  productId: number,
  kind: string(),
  full: boolean,
  fullChargedAtMs: number,
  batteryRuntimeMs: number,
  previousBatteryRuntimeMs: number,
  consumedPercent: number,
  previousConsumedPercent: number,
  batteryActiveMs: number,
  previousBatteryActiveMs: number,
  drainPoints: number,
  drainMs: number,
  drainByRate,
  batteryRuntimeComplete: boolean,
  lowThreshold: number,
  hoursPerFull: number,
  healthPercent: number,
  healthFadeAtMs: number,
  firmware: string(),
  mouseConfig: object({
    target: string(),
    dpi: number,
    stage: number,
    stages: list(number),
    dpiRanges: list(list(number, 3)),
    pollingHz: number,
    pollingChoices: list(number),
    volatile: boolean,
    verified: boolean,
    buttons: list(
      object({
        actuation: number,
        rapidTrigger: number,
        haptics: number,
        maxActuation: number,
        maxRapidTrigger: number,
        maxHaptics: number,
      }),
    ),
  }),
  vendorApp: boolean,
  updatedAtMs: number,
});

/** Everything `build` in devices/report.rs writes, in 0.6.2 and since. */
const DEVICE_REPORT = object({
  kind: string(),
  format: number,
  appVersion: string(),
  os: string(),
  experimentalDevices: boolean,
  seen: list(SEEN, MAX_SEEN),
  hid: list(
    object({
      vendorId: string(),
      productId: string(),
      release: string(),
      usagePage: string(),
      usage: string(),
      interface: number,
      collection: string(),
      interfaceHint: string(),
      bus: string(),
      manufacturer: string(),
      product: string(),
      reportDescriptor: string(DESCRIPTOR_TEXT),
    }),
    MAX_HID,
  ),
  bluetooth: list(object({ name: string(), enumerator: string(), hardwareId: string(), battery: number })),
  audioOutputs: list(object({ name: string(), default: boolean })),
  vendorApps: list(string()),
  // `data` holds at most 64 bytes, so it fits in the usual length.
  hidTrace: list(object({ atMs: number, device: string(), op: string(), data: string(), result: string(ERROR_TEXT) })),
});

/** The copy of a device report that is forwarded: known fields only. */
export function knownFields(report) {
  return DEVICE_REPORT(report, "");
}

const HEX4 = /^[0-9a-f]{4}$/;

/**
 * Why a learned device is not one, or `null`. Every field has a fixed shape,
 * in the ranges of `LearnedDevice::validate` in devices/learned.rs: the app
 * drops a catalog entry outside them.
 */
export function invalidLearned(device) {
  if (!device || typeof device !== "object" || Array.isArray(device)) return "no device";
  const int = (v, lo, hi) => Number.isInteger(v) && v >= lo && v <= hi;
  const name = typeof device.name === "string" ? device.name.trim() : "";
  // Half an emoji is no text the app could have written.
  if (!name || [...name].length > 120 || /[\p{Cc}\p{Cs}]/u.test(name)) return "bad name";
  const hex = (v) => typeof v === "string" && HEX4.test(v);
  if (!hex(device.vendorId) || !hex(device.productId) || !hex(device.usagePage)) return "bad ids";
  if (device.usage != null && !hex(device.usage)) return "bad usage";
  if (device.interface != null && !int(device.interface, -1, 64)) return "bad interface";
  if (!int(device.reportId, 0, 255) || !int(device.byteOffset, 0, 15) || !int(device.maxValue, 0, 100)) {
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
  try {
    knownFields(report);
  } catch (error) {
    if (error instanceof Refused) return error.message;
    throw error;
  }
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
    // 4 is SUPPRESS_EMBEDS: no previews.
    JSON.stringify({ content: summary(report), allowed_mentions: { parse: [] }, flags: 4 }),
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
 * Who a request counts as: the network it came from, since the addresses of
 * one connection change within it. The first three numbers of an IPv4 address,
 * also of one written as IPv6 (`::ffff:1.2.3.4`), or the first four groups of
 * an IPv6 one.
 */
export function senderKey(ip) {
  const v4 = (parts) => `${parts.slice(0, 3).join(".")}.0/24`;
  const text = String(ip ?? "");
  const parts = text.split(".");
  if (parts.length === 4 && parts.every((part) => /^(0|[1-9]\d{0,2})$/.test(part) && Number(part) <= 255)) return v4(parts);
  if (!/^[0-9a-f:.]+$/i.test(text)) return "unknown";
  let host;
  try {
    // Lower case, no leading zeros, an IPv4 tail as two groups, one "::" at most.
    host = new URL(`http://[${text}]/`).hostname.slice(1, -1);
  } catch {
    return "unknown";
  }
  const [head, tail] = host.split("::").map((side) => (side ? side.split(":") : []));
  const groups = tail ? [...head, ...Array(8 - head.length - tail.length).fill("0"), ...tail] : head;
  if (groups.slice(0, 6).join(":") === "0:0:0:0:0:ffff") {
    const [high, low] = groups.slice(6).map((group) => parseInt(group, 16));
    return v4([high >> 8, high & 255, low >> 8]);
  }
  return `${groups.slice(0, 4).join(":")}::/64`;
}

/**
 * A tag that is the same for every record from one network and tells nothing
 * about it: the first 6 bytes of HMAC-SHA256(salt, `senderKey`). Without the
 * salt (a Worker secret) it cannot be reversed by trying every IPv4 network.
 * `build_locations.py` counts distinct tags, so one person sharing the same
 * device three times is still one record.
 */
export async function senderTag(salt, sender) {
  const bytes = (text) => new TextEncoder().encode(text);
  const key = await crypto.subtle.importKey("raw", bytes(salt), { name: "HMAC", hash: "SHA-256" }, false, ["sign"]);
  const mac = new Uint8Array(await crypto.subtle.sign("HMAC", key, bytes(sender)));
  return [...mac.slice(0, 6)].map((byte) => byte.toString(16).padStart(2, "0")).join("");
}

/**
 * One request per sender a minute, and a ceiling for everyone together:
 * "wait" when either is reached, "refuse" when this deployment lacks one.
 */
async function limited(env, sender) {
  if (!env.REPORT_LIMITER || !env.GLOBAL_LIMITER) return "refuse";
  for (const [limiter, key] of [
    [env.REPORT_LIMITER, sender],
    [env.GLOBAL_LIMITER, "global"],
  ]) {
    const { success } = await limiter.limit({ key });
    if (!success) return "wait";
  }
  return null;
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

    const sender = senderKey(request.headers.get("cf-connecting-ip"));
    const limit = await limited(env, sender);
    if (limit === "refuse") return json(503, { error: "relay not configured", reason: "a rate limiter binding is missing" });
    if (limit) return json(429, { error: "too many reports" });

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

    if (report.kind === "battery-hub-device-report") {
      report = knownFields(report);
    } else if (env.SENDER_SALT) {
      report = { ...report, sender: await senderTag(env.SENDER_SALT, sender) };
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
