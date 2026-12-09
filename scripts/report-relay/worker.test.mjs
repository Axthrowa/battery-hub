// Copyright (c) 2026 AxthrowA. All rights reserved.
// node --test scripts/report-relay/worker.test.mjs
import assert from "node:assert/strict";
import { afterEach, beforeEach, test } from "node:test";
import worker, { MAX_BYTES, invalidReason, plain, senderTag, summary, webhookUrl } from "./worker.js";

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
  const env = { DISCORD_WEBHOOK: WEBHOOK, REPORT_LIMITER: limiter(), GLOBAL_LIMITER: limiter() };
  const answer = await worker.fetch(request(report()), env);
  assert.equal(answer.status, 200);
  assert.equal(sent.length, 1);
  assert.equal(sent[0].url, WEBHOOK);
  const payload = JSON.parse(sent[0].init.body.get("payload_json"));
  assert.deepEqual(payload.allowed_mentions, { parse: [] });
  assert.match(payload.content, /Battery Hub 0\.3\.32 device report/);
  assert.match(payload.content, /Logitech PRO X2 SUPERSTRIKE \(046d:c54d\) 81%/);
  assert.deepEqual(env.REPORT_LIMITER.keys, ["203.0.113.7"]);
});

test("the webhook never appears in an answer", async () => {
  const env = { DISCORD_WEBHOOK: WEBHOOK };
  globalThis.fetch = async () => new Response("nope", { status: 400 });
  const answer = await worker.fetch(request(report()), env);
  assert.equal(answer.status, 502);
  assert.ok(!(await answer.text()).includes("secret"));
});

test("rate limited clients are refused before Discord is asked", async () => {
  const env = { DISCORD_WEBHOOK: WEBHOOK, REPORT_LIMITER: limiter(false) };
  const answer = await worker.fetch(request(report()), env);
  assert.equal(answer.status, 429);
  assert.equal(sent.length, 0);
});

test("oversized bodies are refused even when content-length lies", async () => {
  const env = { DISCORD_WEBHOOK: WEBHOOK };
  const big = report({ os: "x".repeat(MAX_BYTES) });
  const answer = await worker.fetch(request(big, { "content-length": "10" }), env);
  assert.equal(answer.status, 413);
  assert.equal(sent.length, 0);
});

test("requests that are not device reports are refused", async () => {
  const env = { DISCORD_WEBHOOK: WEBHOOK };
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
  const env = { DISCORD_WEBHOOK: WEBHOOK };
  const answer = await worker.fetch(request(learned()), env);
  assert.equal(answer.status, 200);
  const payload = JSON.parse(sent[0].init.body.get("payload_json"));
  assert.match(payload.content, /learned device: Aula F99 \(3554:fa09\)/);
  assert.match(payload.content, /report 19, byte 3/);
});

test("a learned device of the wrong shape is refused", async () => {
  const env = { DISCORD_WEBHOOK: WEBHOOK };
  for (const bad of [
    learned({ vendorId: "zz" }),
    learned({ byteOffset: 900 }),
    learned({ name: "" }),
    learned({ serial: "ABC123" }),
    { ...learned(), device: null },
    { ...learned(), sender: "000000000000" },
  ]) {
    assert.equal((await worker.fetch(request(bad), env)).status, 400);
  }
  assert.equal(sent.length, 0);
});

test("a learned device carries a sender tag the client cannot choose", async () => {
  const env = { DISCORD_WEBHOOK: WEBHOOK, SENDER_SALT: "salt" };
  const from = (ip) => request(learned(), { "cf-connecting-ip": ip });
  for (const ip of ["198.51.100.7", "198.51.100.7", "203.0.113.9"]) {
    assert.equal((await worker.fetch(from(ip), env)).status, 200);
  }
  const tags = await Promise.all(
    sent.map(async (call) => JSON.parse(await call.init.body.get("files[0]").text()).sender),
  );
  assert.match(tags[0], /^[0-9a-f]{12}$/);
  assert.equal(tags[0], tags[1], "same address, same tag");
  assert.notEqual(tags[0], tags[2], "another address, another tag");
  assert.equal(tags[0], await senderTag("salt", "198.51.100.7"));
  assert.notEqual(tags[0], await senderTag("other", "198.51.100.7"), "the salt changes the tag");
  assert.match(JSON.parse(sent[0].init.body.get("payload_json")).content, /sender [0-9a-f]{12}/);
});

test("an unconfigured relay says so", async () => {
  assert.equal((await worker.fetch(request(report()), {})).status, 503);
});

test("a secret that is not a Discord webhook reads as unconfigured", async () => {
  for (const bad of ["", "   ", "^V", "discord.com/api/webhooks/1/x", "http://discord.com/api/webhooks/1/x", "https://evil.example/api/webhooks/1/x", "https://discord.com/channels/1"]) {
    assert.equal(webhookUrl(bad), null, bad);
    assert.equal((await worker.fetch(request(report()), { DISCORD_WEBHOOK: bad })).status, 503, bad);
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
  const answer = await worker.fetch(request(report()), { DISCORD_WEBHOOK: WEBHOOK });
  assert.equal(answer.status, 502);
});

test("device names cannot format or ping", () => {
  assert.equal(plain("@everyone **bold** `x` [link](http://a)"), "everyone bold x linkhttp://a");
  assert.equal(plain("a\nb\tc"), "a b c");
  assert.equal(plain("x".repeat(100)).length, 60);
});

test("validation and summary edge cases", () => {
  assert.equal(invalidReason(report(), "0.3.32"), null);
  assert.equal(invalidReason(report({ appVersion: "latest" }), "latest"), "bad version");
  assert.equal(invalidReason([], "0.3.32"), "not an object");
  const many = report({ seen: Array.from({ length: 20 }, () => ({ present: true })) });
  assert.match(summary(many), /…$/);
  assert.match(summary(report({ seen: [] })), /no devices seen yet/);
});
