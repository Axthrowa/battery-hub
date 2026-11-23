// Battery Hub for Stream Deck: one key per device, its level as the title.
// It reads Battery Hub's local API (Settings → General → Local API). The plugin
// runs as a page inside Stream Deck, which the API treats as a browser, so it
// needs the token the API settings show once.

/* global WebSocket */
"use strict";

const keys = new Map(); // context -> settings
let deck = null;
let timer = null;

function apiUrl(settings) {
  const port = Number(settings.port) || 47821;
  return `http://127.0.0.1:${port}/devices?token=${encodeURIComponent(settings.token || "")}`;
}

/** The title for one key: "42%" with a name line, "—" when unknown. */
function titleFor(state, settings) {
  const devices = state.devices || [];
  if (!settings.device) {
    return state.lowest == null ? "—" : `${state.lowest}%\nlowest`;
  }
  const device = devices.find((d) => d.id === settings.device);
  if (!device) return "—";
  const level = device.percent == null ? "—" : `${device.percent}%`;
  const mark = device.charging ? "⚡" : device.low ? "!" : "";
  return `${level}${mark}\n${device.name.slice(0, 12)}`;
}

function send(event, context, payload) {
  if (deck && deck.readyState === 1) deck.send(JSON.stringify({ event, context, payload }));
}

async function refresh() {
  // One request per distinct address; most setups have one.
  const byUrl = new Map();
  for (const [context, settings] of keys) {
    const url = apiUrl(settings);
    if (!byUrl.has(url)) byUrl.set(url, []);
    byUrl.get(url).push([context, settings]);
  }
  for (const [url, contexts] of byUrl) {
    let state = null;
    try {
      const res = await fetch(url, { cache: "no-store" });
      if (res.ok) state = await res.json();
    } catch {
      state = null;
    }
    for (const [context, settings] of contexts) {
      if (state) send("setTitle", context, { title: titleFor(state, settings), target: 0 });
      else {
        send("setTitle", context, { title: "off", target: 0 });
        send("showAlert", context);
      }
    }
  }
}

function schedule() {
  clearInterval(timer);
  timer = keys.size ? setInterval(refresh, 30000) : null;
  if (keys.size) void refresh();
}

// Stream Deck calls this once the page has loaded.
// eslint-disable-next-line no-unused-vars
function connectElgatoStreamDeckSocket(port, uuid, registerEvent) {
  deck = new WebSocket(`ws://127.0.0.1:${port}`);
  deck.onopen = () => deck.send(JSON.stringify({ event: registerEvent, uuid }));
  deck.onmessage = (message) => {
    const { event, context, payload } = JSON.parse(message.data);
    switch (event) {
      case "willAppear":
      case "didReceiveSettings":
        keys.set(context, (payload && payload.settings) || {});
        schedule();
        break;
      case "willDisappear":
        keys.delete(context);
        schedule();
        break;
      case "keyUp":
        void refresh();
        break;
      default:
        break;
    }
  };
}
