// Copyright (c) 2026 AxthrowA. All rights reserved.
// End-to-end smoke test: the real app under tauri-driver. The window opens, the
// dashboard draws, every settings tab renders, and a setting survives a reload.
//
// CI only (.github/workflows/ci.yml → e2e). It writes to the app's own
// settings, and with the single-instance plugin a running Battery Hub would
// take the launch, so it refuses to run on a desktop unless told to.
//
//   node e2e/smoke.mjs <path to battery-hub.exe> [webdriver url]
//
// Plain WebDriver over fetch; the checks run as scripts in the page, so the
// selectors do not depend on the language.

const [exe, driver = "http://127.0.0.1:4444"] = process.argv.slice(2);
if (!exe) {
  console.error("usage: node e2e/smoke.mjs <battery-hub.exe> [webdriver url]");
  process.exit(2);
}
if (!process.env.CI && !process.env.BATTERY_HUB_E2E) {
  console.error("Refusing to run outside CI: it changes this machine's Battery Hub settings. Set BATTERY_HUB_E2E=1 to run anyway.");
  process.exit(2);
}

async function call(method, path, body) {
  const res = await fetch(`${driver}${path}`, {
    method,
    headers: { "content-type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const json = await res.json().catch(() => ({}));
  if (!res.ok) throw new Error(`${method} ${path}: ${res.status} ${JSON.stringify(json.value ?? json)}`);
  return json.value;
}

let session = null;
const run = (script, ...args) => call("POST", `/session/${session}/execute/sync`, { script, args });

/** Poll a page script until it returns something truthy. */
async function until(what, script, ...args) {
  const deadline = Date.now() + 20_000;
  for (;;) {
    const value = await run(script, ...args).catch(() => null);
    if (value) return value;
    if (Date.now() > deadline) throw new Error(`timed out waiting for ${what}`);
    await new Promise((r) => setTimeout(r, 250));
  }
}

const click = (selector) =>
  run("const el = document.querySelector(arguments[0]); if (!el) return false; el.click(); return true;", selector);

async function main() {
  const created = await call("POST", "/session", {
    capabilities: { alwaysMatch: { browserName: "wry", "tauri:options": { application: exe } } },
  });
  session = created.sessionId;

  await until("the dashboard", "return document.querySelector('.app-title')?.textContent && document.querySelector('.device-grid')");
  const columns = await run("return document.querySelector('.device-grid').dataset.columns");
  console.log(`dashboard drawn (${columns} card(s) per row)`);

  if (!(await click(".settings-trigger"))) throw new Error("no settings button");
  await until("the settings panel", "return document.getElementById('settings-tabpanel')");
  for (const tab of ["appearance", "general", "notifications", "games", "images"]) {
    await click(`#settings-tab-${tab}`);
    const text = await until(
      `the ${tab} tab`,
      "const p = document.getElementById('settings-tabpanel'); return p && p.getAttribute('aria-labelledby') === 'settings-tab-' + arguments[0] && p.innerText.trim().length > 0 && p.innerText.length",
      tab,
    );
    console.log(`tab ${tab}: ${text} characters`);
  }

  // Appearance → cards per row: the first button group on that tab.
  await click("#settings-tab-appearance");
  const wanted = columns === "1" ? "2" : "1";
  await until(
    "the cards-per-row choice",
    "const b = [...document.querySelectorAll('#settings-tabpanel [role=group] .settings-choice')][arguments[0] === '1' ? 0 : 1]; if (!b) return false; b.click(); return true;",
    wanted,
  );
  await until("the grid to follow", "return document.querySelector('.device-grid')?.dataset.columns === arguments[0]", wanted);
  // The store writes after the change settles; give it a moment before reloading.
  await new Promise((r) => setTimeout(r, 1500));
  await run("location.reload()");
  await until("the dashboard after reload", "return document.querySelector('.device-grid')?.dataset.columns", wanted).then((now) => {
    if (now !== wanted) throw new Error(`setting lost on reload: ${now}, wanted ${wanted}`);
  });
  console.log(`cards per row kept across a reload (${wanted})`);
}

try {
  await main();
  console.log("e2e smoke: passed");
} catch (error) {
  console.error(`e2e smoke: FAILED — ${error.message}`);
  process.exitCode = 1;
} finally {
  if (session) await call("DELETE", `/session/${session}`).catch(() => {});
}
