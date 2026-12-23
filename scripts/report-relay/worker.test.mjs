// Copyright (c) 2026 AxthrowA. All rights reserved.
// node --test scripts/report-relay/worker.test.mjs
import assert from "node:assert/strict";
import { afterEach, beforeEach, test } from "node:test";
import worker, { MAX_BYTES, invalidReason, plain, senderKey, senderTag, summary, webhookUrl } from "./worker.js";

const WEBHOOK = "https://discord.com/api/webhooks/1/secret";

function report(overrides = {}) {
  return {
    kind: "battery-hub-device-report",
    format: 1,
    appVersion: "0.3.32",
    os: "windows",
    experimentalDevices: false,
    seen: [
      {
        brandLabel: "Logitech",
        product: "PRO X2",
        model: "PRO X2 SUPERSTRIKE",
        vendorId: 0x046d,
        productId: 0xc54d,
        ok: true,
        present: true,
        percent: 81,
      },
    ],
    hid: [],
    ...overrides,
  };
}

function request(body, headers = {}) {
  const text = typeof body === "string" ? body : JSON.stringify(body);
  return new Request("https://relay.example/report", {
    method: "POST",
    body: text,
    headers: {
      "content-type": "application/json",
      "user-agent": "BatteryHub/0.3.32",
      "x-battery-hub-version": "0.3.32",
      "cf-connecting-ip": "203.0.113.7",
      ...headers,
    },
  });
}

function limiter(allow = true) {
  const keys = [];
  return {
    keys,
    limit: async ({ key }) => {
      keys.push(key);
      return { success: allow };
    },
  };
}

/** The bindings of a relay that is set up, with limiters that let everything pass. */
function relay(overrides = {}) {
  return { DISCORD_WEBHOOK: WEBHOOK, REPORT_LIMITER: limiter(), GLOBAL_LIMITER: limiter(), ...overrides };
}

/** The file attached to the nth message. */
async function attached(n = 0) {
  return JSON.parse(await sent[n].init.body.get("files[0]").text());
}

/** One device with every field `DeviceReading` writes into a report. */
const SEEN = {
  brand: "logitech",
  brandLabel: "Logitech",
  manufacturer: "Logitech",
  model: "PRO X2 SUPERSTRIKE",
  catalogId: "logitech-pro-x2-superstrike",
  identityConfidence: "hardware",
  ok: true,
  percent: 81,
  percentRange: [80, 82],
  charging: false,
  transport: "2.4 GHz",
  product: "PRO X2",
  error: null,
  present: true,
  taught: false,
  unverified: false,
  confidence: 70,
  doubts: ["jump", "stale"],
  rank: 40,
  trust: "proven",
  vendorId: 0x046d,
  productId: 0xc54d,
  kind: "mouse",
  full: false,
  fullChargedAtMs: 1700000000000,
  batteryRuntimeMs: 3600000,
  previousBatteryRuntimeMs: null,
  consumedPercent: 19,
  previousConsumedPercent: 60,
  batteryActiveMs: 1800000,
  previousBatteryActiveMs: 7200000,
  drainPoints: 45,
  drainMs: 3600000,
  drainByRate: { 1000: [45, 3600000], 8000: [5, 60000] },
  drainByGame: { "game.exe": [45, 3600000] },
  batteryRuntimeComplete: false,
  historyKey: "model:logitech:prox2",
  lowThreshold: 20,
  hoursPerFull: 61.5,
  healthPercent: 97,
  healthFadeAtMs: null,
  firmware: "1.2.3",
  mouseConfig: {
    target: "logitech:c54d:1",
    dpi: 1600,
    stage: null,
    stages: [800, 1600],
    dpiRanges: [[100, 32000, 50]],
    pollingHz: 1000,
    pollingChoices: [1000, 8000],
    volatile: false,
    verified: true,
    buttons: [{ actuation: 1, rapidTrigger: 2, haptics: 3, maxActuation: 10, maxRapidTrigger: 5, maxHaptics: 5 }],
  },
  vendorApp: true,
  updatedAtMs: 1700000000000,
};

/** A full report of 0.6.2. */
const REPORT_062 = {
  kind: "battery-hub-device-report",
  format: 1,
  appVersion: "0.6.2",
  os: "windows",
  experimentalDevices: false,
  seen: [SEEN, { ...SEEN, transport: "Bluetooth", historyKey: "model:logitech:prox2lightspeed" }],
  hid: [
    {
      vendorId: "046d",
      productId: "c54d",
      release: "0100",
      usagePage: "ff00",
      usage: "0001",
      interface: 2,
      collection: "col01",
      interfaceHint: "mi_02",
      bus: "Usb",
      manufacturer: "Logitech",
      product: "USB Receiver",
      reportDescriptor: "06 00 FF 09 01",
    },
    { vendorId: "046d", productId: "b034", interface: -1, collection: null, bus: "Bluetooth", product: null, reportDescriptor: null },
  ],
  bluetooth: [
    { name: "Headset", enumerator: "BTHLE", hardwareId: "BTHLE\\Dev_…", battery: 80 },
    { name: "Keyboard", enumerator: "BTHENUM", hardwareId: "", battery: null },
  ],
  audioOutputs: [{ name: "Speakers", default: true }],
  vendorApps: ["lghub.exe"],
  hidTrace: [{ atMs: 1200, device: "046d:c54d ff00", op: "write", data: "10 01 00", result: "ok" }],
};

function without(entry, ...keys) {
  return Object.fromEntries(Object.entries(entry).filter(([key]) => !keys.includes(key)));
}

/** A full report as the app builds it now, without the names nobody ticked. */
const REPORT_NOW = {
  ...without(REPORT_062, "bluetooth"),
  appVersion: "0.6.3",
  seen: [
    SEEN,
    {
      ...without(SEEN, "product", "model", "brand", "brandLabel", "manufacturer", "mouseConfig", "vendorApp", "drainByRate", "drainByGame"),
      transport: "Bluetooth",
      historyKey: "id:h0123456789abcdef:Headset",
    },
    { ...SEEN, historyKey: null },
  ],
  hid: [REPORT_062.hid[0], without(REPORT_062.hid[1], "product")],
  audioOutputs: [{ default: true }],
};

/** What the channel gets of a report: everything but the two fields left out on purpose. */
function expected(full) {
  return { ...full, seen: full.seen.map((device) => without(device, "historyKey", "drainByGame")) };
}

let sent;
const realFetch = globalThis.fetch;
beforeEach(() => {
  sent = [];
  globalThis.fetch = async (url, init) => {
    sent.push({ url, init });
    return new Response(null, { status: 204 });
  };
});
afterEach(() => {
  globalThis.fetch = realFetch;
});

test("a valid report is forwarded with mentions off and a summary built here", async () => {
  const env = relay();
  const answer = await worker.fetch(request(report()), env);
  assert.equal(answer.status, 200);
  assert.equal(sent.length, 1);
  assert.equal(sent[0].url, WEBHOOK);
  const payload = JSON.parse(sent[0].init.body.get("payload_json"));
  assert.deepEqual(payload.allowed_mentions, { parse: [] });
  assert.equal(payload.flags, 4, "no link previews");
  assert.match(payload.content, /Battery Hub 0\.3\.32 device report/);
  assert.match(payload.content, /Logitech PRO X2 SUPERSTRIKE \(046d:c54d\) 81%/);
  assert.deepEqual(env.REPORT_LIMITER.keys, ["203.0.113.0/24"]);
  assert.deepEqual(env.GLOBAL_LIMITER.keys, ["global"]);
});

test("the webhook never appears in an answer", async () => {
  const env = relay();
  globalThis.fetch = async () => new Response("nope", { status: 400 });
  const answer = await worker.fetch(request(report()), env);
  assert.equal(answer.status, 502);
  assert.ok(!(await answer.text()).includes("secret"));
});

test("rate limited clients are refused before Discord is asked", async () => {
  for (const full of [{ REPORT_LIMITER: limiter(false) }, { GLOBAL_LIMITER: limiter(false) }]) {
    assert.equal((await worker.fetch(request(report()), relay(full))).status, 429);
  }
  assert.equal(sent.length, 0);
});

test("a missing limiter refuses", async () => {
  for (const missing of ["REPORT_LIMITER", "GLOBAL_LIMITER"]) {
    const env = relay({ [missing]: undefined });
    for (const body of [report(), learned()]) {
      const asked = request(body);
      assert.equal((await worker.fetch(asked, env)).status, 503, missing);
      assert.equal(asked.bodyUsed, false, "the body is not read");
    }
  }
  assert.equal(sent.length, 0);
});

test("a 0.6.2 report is still accepted", async () => {
  const headers = { "x-battery-hub-version": "0.6.2" };
  assert.equal((await worker.fetch(request(REPORT_062, headers), relay())).status, 200);
  assert.deepEqual(await attached(), expected(REPORT_062));
});

test("a report of this version is accepted, with and without names", async () => {
  const headers = { "x-battery-hub-version": "0.6.3" };
  const named = { ...REPORT_NOW, bluetooth: REPORT_062.bluetooth, audioOutputs: REPORT_062.audioOutputs };
  for (const [n, body] of [REPORT_NOW, named].entries()) {
    assert.equal((await worker.fetch(request(body, headers), relay())).status, 200);
    assert.deepEqual(await attached(n), expected(body));
  }
});

test("an unknown field never reaches Discord", async () => {
  const extra = { extraField: "LEAK" };
  const button = { ...SEEN.mouseConfig.buttons[0], ...extra };
  const body = {
    ...REPORT_062,
    ...extra,
    seen: [{ ...SEEN, ...extra, drainByRate: { ...SEEN.drainByRate, LEAK: [1, 2] }, mouseConfig: { ...SEEN.mouseConfig, ...extra, buttons: [button] } }],
  };
  for (const key of ["hid", "bluetooth", "audioOutputs", "hidTrace"]) {
    body[key] = REPORT_062[key].map((entry) => ({ ...entry, ...extra }));
  }
  assert.equal((await worker.fetch(request(body, { "x-battery-hub-version": "0.6.2" }), relay())).status, 200);
  assert.ok(!sent[0].init.body.get("payload_json").includes("LEAK"));
  assert.deepEqual(await attached(), expected({ ...REPORT_062, seen: [SEEN] }));
});

test("a known field of the wrong type refuses the report and is named", () => {
  const seen = (fields) => report({ seen: [{ ...SEEN, ...fields }] });
  const hid = (fields) => report({ hid: [fields] });
  for (const [body, reason] of [
    [report({ os: 1 }), "bad os"],
    [report({ experimentalDevices: "no" }), "bad experimentalDevices"],
    [report({ seen: [null] }), "bad seen[0]"],
    [report({ seen: [[]] }), "bad seen[0]"],
    [seen({ product: { a: 1 } }), "bad seen[0].product"],
    [seen({ percent: "81" }), "bad seen[0].percent"],
    [seen({ ok: 1 }), "bad seen[0].ok"],
    [seen({ doubts: [1] }), "bad seen[0].doubts[0]"],
    [seen({ drainByRate: { 1000: "x" } }), "bad seen[0].drainByRate.1000"],
    [seen({ mouseConfig: { buttons: [{ haptics: "x" }] } }), "bad seen[0].mouseConfig.buttons[0].haptics"],
    [hid({ vendorId: 5 }), "bad hid[0].vendorId"],
    [report({ bluetooth: {} }), "bad bluetooth"],
    [report({ vendorApps: [null] }), "bad vendorApps[0]"],
    [report({ hidTrace: [{ data: [1] }] }), "bad hidTrace[0].data"],
  ]) {
    assert.equal(invalidReason(body, "0.3.32"), reason);
  }
  const infinite = JSON.parse(JSON.stringify(seen({ percent: 7 })).replace('"percent":7', '"percent":1e999'));
  assert.equal(invalidReason(infinite, "0.3.32"), "bad seen[0].percent");
});

test("long texts and lists are cut, and what the app really writes fits", async () => {
  const descriptor = Array(4096).fill("FF").join(" ");
  const frame = Array(64).fill("FF").join(" ");
  const body = report({
    seen: [{ product: "x".repeat(5000), error: "e".repeat(5000) }],
    hid: [{ reportDescriptor: descriptor }, { reportDescriptor: descriptor.repeat(2) }],
    hidTrace: Array(600).fill({ data: frame, result: "ok" }),
  });
  assert.equal((await worker.fetch(request(body), relay())).status, 200);
  const file = await attached();
  assert.equal(file.seen[0].product.length, 200);
  assert.equal(file.seen[0].error.length, 500);
  assert.equal(file.hid[0].reportDescriptor, descriptor);
  assert.equal(file.hid[1].reportDescriptor.length, 3 * 4096);
  assert.equal(file.hidTrace.length, 512);
  assert.equal(file.hidTrace[0].data, frame);
});

test("a text cut inside an emoji leaves no half of it", async () => {
  const product = `${"x".repeat(199)}\u{1F3A7}`;
  assert.equal((await worker.fetch(request(report({ seen: [{ product }] })), relay())).status, 200);
  assert.equal((await attached()).seen[0].product, `${"x".repeat(199)}\ufffd`);
  assert.equal(plain(`${"x".repeat(59)}\u{1F3A7}`), `${"x".repeat(59)}\ufffd`);
});

test("at most 64 report rates are forwarded", async () => {
  const drainByRate = Object.fromEntries(Array.from({ length: 65 }, (_, i) => [i + 1, [1, 2]]));
  assert.equal((await worker.fetch(request(report({ seen: [{ drainByRate }] })), relay())).status, 200);
  assert.equal(Object.keys((await attached()).seen[0].drainByRate).length, 64);
});

test("an unexpected exception while checking does not accept the report", async (t) => {
  t.mock.method(Number, "isFinite", () => {
    throw new TypeError("unexpected");
  });
  assert.throws(() => invalidReason(report(), "0.3.32"), /unexpected/);
  await assert.rejects(worker.fetch(request(report()), relay()), /unexpected/);
  assert.equal(sent.length, 0);
});

test("oversized bodies are refused even when content-length lies", async () => {
  const env = relay();
  const big = report({ os: "x".repeat(MAX_BYTES) });
  const answer = await worker.fetch(request(big, { "content-length": "10" }), env);
  assert.equal(answer.status, 413);
  assert.equal(sent.length, 0);
});

test("requests that are not device reports are refused", async () => {
  const env = relay();
  const cases = [
    [request(report(), { "content-type": "text/plain" }), 415],
    [request(report(), { "user-agent": "curl/8" }), 403],
    [request("{not json"), 400],
    [request(report({ kind: "spam" })), 400],
    [request(report(), { "x-battery-hub-version": "9.9.9" }), 400],
    [request(report({ seen: "x" })), 400],
    [new Request("https://relay.example/report"), 405],
    [new Request("https://relay.example/other", { method: "POST" }), 404],
  ];
  for (const [req, status] of cases) {
    assert.equal((await worker.fetch(req, env)).status, status);
  }
  assert.equal(sent.length, 0);
});

function learned(overrides = {}) {
  return {
    kind: "battery-hub-learned-device",
    format: 1,
    appVersion: "0.3.32",
    device: {
      name: "Aula F99",
      vendorId: "3554",
      productId: "fa09",
      usagePage: "ff02",
      usage: null,
      interface: 2,
      reportId: 19,
      byteOffset: 3,
      maxValue: 100,
      ...overrides,
    },
  };
}

test("a learned device is forwarded with its location in the message", async () => {
  const env = relay();
  const answer = await worker.fetch(request(learned()), env);
  assert.equal(answer.status, 200);
  const payload = JSON.parse(sent[0].init.body.get("payload_json"));
  assert.match(payload.content, /learned device: Aula F99 \(3554:fa09\)/);
  assert.match(payload.content, /report 19, byte 3/);
});

test("a learned device of the wrong shape is refused", async () => {
  const env = relay();
  for (const bad of [
    learned({ vendorId: "zz" }),
    learned({ vendorId: ["3554"] }),
    learned({ productId: 9999 }),
    learned({ name: "" }),
    learned({ serial: "ABC123" }),
    { ...learned(), device: null },
    { ...learned(), sender: "000000000000" },
  ]) {
    assert.equal((await worker.fetch(request(bad), env)).status, 400);
  }
  assert.equal(sent.length, 0);
});

test("a learned device past the app's ranges is refused", () => {
  const reason = (fields) => invalidReason(learned(fields), "0.3.32");
  for (const good of [{ byteOffset: 15 }, { maxValue: 0 }, { maxValue: 100 }, { interface: -1 }, { interface: 64 }, { interface: null }]) {
    assert.equal(reason(good), null, JSON.stringify(good));
  }
  for (const bad of [{ byteOffset: 16 }, { byteOffset: -1 }, { maxValue: 101 }, { interface: -2 }, { interface: 65 }, { reportId: 256 }]) {
    assert.match(reason(bad), /^bad (location|interface)$/, JSON.stringify(bad));
  }
});

test("a learned name has 1 to 120 characters, counted as the app does", () => {
  for (const good of ["x".repeat(120), "\u{1F3A7}".repeat(120), ` ${"x".repeat(120)} `, "Клавиатура", "Kulaklığım"]) {
    assert.equal(invalidReason(learned({ name: good }), "0.3.32"), null, good);
  }
  for (const bad of ["x".repeat(121), "\u{1F3A7}".repeat(121), "   ", "a\nb", "a\u0085b", "a\ud83d", 7]) {
    assert.equal(invalidReason(learned({ name: bad }), "0.3.32"), "bad name", JSON.stringify(bad));
  }
});

test("a learned device carries a sender tag the client cannot choose", async () => {
  const env = relay({ SENDER_SALT: "salt" });
  const from = (ip) => request(learned(), { "cf-connecting-ip": ip });
  for (const ip of ["198.51.100.7", "198.51.100.200", "203.0.113.9"]) {
    assert.equal((await worker.fetch(from(ip), env)).status, 200);
  }
  const tags = [];
  for (const n of sent.keys()) tags.push((await attached(n)).sender);
  assert.match(tags[0], /^[0-9a-f]{12}$/);
  assert.equal(tags[0], tags[1], "same network, same tag");
  assert.notEqual(tags[0], tags[2], "another network, another tag");
  assert.equal(tags[0], await senderTag("salt", "198.51.100.0/24"));
  assert.notEqual(tags[0], await senderTag("other", "198.51.100.0/24"), "the salt changes the tag");
  assert.match(JSON.parse(sent[0].init.body.get("payload_json")).content, /sender [0-9a-f]{12}/);
});

test("two addresses in one /24 share a sender", () => {
  assert.equal(senderKey("198.51.100.7"), "198.51.100.0/24");
  assert.equal(senderKey("198.51.100.200"), "198.51.100.0/24");
  assert.notEqual(senderKey("198.51.101.7"), senderKey("198.51.100.7"));
  // The same IPv4 address, written as an IPv6 one.
  for (const mapped of ["::ffff:198.51.100.7", "::FFFF:c633:6407", "0:0:0:0:0:ffff:198.51.100.7"]) {
    assert.equal(senderKey(mapped), "198.51.100.0/24", mapped);
  }
});

test("two addresses in one /64 share a sender", () => {
  for (const ip of ["2001:db8:0:1::1", "2001:DB8:0:1:ffff:0:0:2", "2001:0db8:0000:0001::", "2001:db8::1:0:0:0:3"]) {
    assert.equal(senderKey(ip), "2001:db8:0:1::/64", ip);
  }
  assert.equal(senderKey("2001:db8:0:2::1"), "2001:db8:0:2::/64");
  assert.equal(senderKey("2001:db8::"), "2001:db8:0:0::/64");
  assert.equal(senderKey("::1"), "0:0:0:0::/64");
  assert.equal(senderKey("1:2:3:4:5:6:7::"), "1:2:3:4::/64");
});

test("a sender that is no address is unknown", async () => {
  for (const bad of [null, undefined, "", " ", "unknown", "1.2.3", "1.2.3.256", "1.2.3.4.5", "01.2.3.4", "1.2.3.4:80", "1::2::3", "1:2:3", "12345::", "fe80::1%eth0", "[::1]", "::1]/x[", "::ffff:1.2.3.999"]) {
    assert.equal(senderKey(bad), "unknown", String(bad));
  }
  const env = relay();
  const nameless = request(report());
  nameless.headers.delete("cf-connecting-ip");
  assert.equal((await worker.fetch(nameless, env)).status, 200);
  assert.deepEqual(env.REPORT_LIMITER.keys, ["unknown"]);
});

test("an unconfigured relay says so", async () => {
  assert.equal((await worker.fetch(request(report()), relay({ DISCORD_WEBHOOK: undefined }))).status, 503);
});

test("a secret that is not a Discord webhook reads as unconfigured", async () => {
  for (const bad of ["", "   ", "^V", "discord.com/api/webhooks/1/x", "http://discord.com/api/webhooks/1/x", "https://evil.example/api/webhooks/1/x", "https://discord.com/channels/1"]) {
    assert.equal(webhookUrl(bad), null, bad);
    assert.equal((await worker.fetch(request(report()), relay({ DISCORD_WEBHOOK: bad }))).status, 503, bad);
  }
  assert.equal(sent.length, 0);
  assert.equal(webhookUrl(`  ${WEBHOOK}\r\n`), WEBHOOK, "pasted whitespace is trimmed");
  assert.equal(webhookUrl("https://discordapp.com/api/webhooks/1/x"), "https://discordapp.com/api/webhooks/1/x");
  assert.equal(webhookUrl(`"${WEBHOOK}"`), WEBHOOK, "pasted quotes are dropped");
  assert.equal(webhookUrl("https://discord.com/api/v10/webhooks/1/secret"), "https://discord.com/api/v10/webhooks/1/secret");
  assert.equal(webhookUrl("https://discord.com/api/webhooks/1"), null, "no token");
});

test("an unreachable Discord is a 502, not an exception", async () => {
  globalThis.fetch = async () => {
    throw new TypeError("network down");
  };
  const answer = await worker.fetch(request(report()), relay());
  assert.equal(answer.status, 502);
});

test("device names cannot format or ping", () => {
  assert.equal(plain("@everyone **bold** `x` [link](http://a)"), "everyone bold x linkhttp: //a");
  assert.equal(plain("a\nb\tc"), "a b c");
  assert.equal(plain("x".repeat(100)).length, 60);
  assert.equal(plain("a\u202eb\u200bc\u2066d\ufeffe\u00adf\u0085g"), "abcdef g");
});

test("nothing in a name becomes a link or an invite", () => {
  for (const [name, shown] of [
    ["https://a.example/b", "https: //a.example /b"],
    ["http:/*/a", "http: //a"],
    ["https:\u200b//a", "https: //a"],
    ["discord.gg/abc", "discord.gg /abc"],
    ["Discord.\u200bGG/abc", "Discord.GG /abc"],
    ["discord.com/invite/abc", "discord.com /invite/abc"],
    ["discordapp.com/invite/abc", "discordapp.com /invite/abc"],
  ]) {
    assert.equal(plain(name), shown);
  }
});

test("ordinary device names stay readable", () => {
  for (const name of ["Ayşe'nin Kulaklığı", "Клавиатура Ёлка", "Größe Maus", "Ratón señal", "無線マウス", "سماعة", "MX Master 3S", "WH-1000XM5 / USB-C", "G502 2.4 GHz (v1.2)".replace(/[()]/g, ""), "Pad 🎧", "Mouse ❤️"]) {
    assert.equal(plain(name), name);
  }
  assert.equal(plain("Pad 👩\u200d💻"), "Pad 👩💻", "only the joiner goes");
});

test("validation and summary edge cases", () => {
  assert.equal(invalidReason(report(), "0.3.32"), null);
  assert.equal(invalidReason(report({ appVersion: "latest" }), "latest"), "bad version");
  assert.equal(invalidReason([], "0.3.32"), "not an object");
  const many = report({ seen: Array.from({ length: 20 }, () => ({ present: true })) });
  assert.match(summary(many), /…$/);
  assert.match(summary(report({ seen: [] })), /no devices seen yet/);
});
