# Battery Hub

Multi-brand wireless battery monitor for Windows (Tauri 2 + React).

Created and maintained by **AxthrowA**. Source ownership and third-party asset
notes are in [COPYRIGHT.md](COPYRIGHT.md).
Build, signature, and public-distribution checks are in [RELEASE.md](RELEASE.md).

The redesigned dashboard puts connection state and battery alerts first, with
clear device cards, a fixed refresh/add toolbar, and five distinct layouts:
Classic, Glass, Studio, Compact, and Mosaic. The smaller overview leaves more
space for device cards. Every style defaults to two devices per row, and the
Appearance settings can switch to one; Mosaic uses smaller square cards.
Settings are grouped into Appearance,
General, Alerts, and Images. Light/dark mode, accent colour, and user-selected
imagery remain adjustable, and the chosen style is restored on reopen.
Each card records the day and time a device most recently reached a full
charge, how many percentage points have been used since then, and the
full-to-recharge runtime. This history is persisted by
the tray process, so closing the dashboard does not stop the measurement.
`?preview=1` loads synthetic devices only in the non-Tauri development browser
for visual QA; the production bundle does not contain this fixture.
While the dashboard is open, every device reader uses a faster battery-check
cadence. In the tray, connected devices and present receivers are still retried
even when their current battery reading is unavailable, so changing from USB
charging to a wireless link does not require a manual refresh. Logitech HID++
also queries known receiver slots first; a USB topology change invalidates that
cache, and a periodic full sweep still finds new slots.

## How devices are found

Every poll runs these readers in parallel and merges them (duplicates collapse,
a vendor reading beats a generic one):

| Reader | Covers |
|--------|--------|
| `devices/ble_gatt.rs` | Any paired Bluetooth LE device exposing GATT Battery Service `0x180F` / Battery Level `0x2A19` |
| `devices/windows_battery.rs` | Windows `System.Devices.BatteryLife` plus compatible Bluetooth/AEP battery properties across all present SetupAPI device nodes |
| `devices/wireless_inventory.rs` | Connected Windows Bluetooth Classic/LE association endpoints plus HID devices advertised as wireless, including 2.4 GHz receivers; also reads Windows manufacturer/model metadata and device thumbnails |
| `devices/hid_battery.rs` | Any HID device whose report descriptor declares `Battery Strength` (page `0x06`) or Battery System (page `0x85`) |
| `devices/razer.rs` | Razer BlackShark V2 HyperSpeed — vendor HID over the HyperSpeed dongle |
| `devices/logitech.rs` | Logitech HID++ `0x1000` / `0x1001` on the USB receiver |
| `devices/ajazz.rs` | Ajazz 2.4 GHz custom HID |
| `devices/soundcore.rs` | Soundcore / Anker over Bluetooth |

`devices/hid_descriptor.rs` is the HID report-descriptor parser behind the
generic path — it locates the exact bits holding the state of charge, so no
byte guessing is involved. It is pure logic and unit tested:

```bash
cargo test --manifest-path src-tauri/Cargo.toml hid_descriptor
```

## Connected devices, names and artwork

Discovery and battery measurement are intentionally separate. A connected
wireless device is shown even when it exposes no readable battery protocol; in
that case its card says it was detected and displays `—` instead of inventing a
percentage. Detection is not limited to a supported-brand list: Windows
Bluetooth endpoints and USB HID products that identify themselves as wireless
are inventoried regardless of maker. Reported manufacturer and model names are
used for unknown brands too. Windows' endpoint id, manufacturer, model and
local device thumbnail are kept with the reading when available. Battery
readers are matched to inventory by physical identity before falling back to
specific names; distinct peripherals behind one receiver retain separate
battery cards. The local model catalogue then matches
model-specific HID ids or exact device names and supplies a canonical brand,
model, logo and device illustration. The artwork order is: matched catalogue
illustration, Windows thumbnail, then a bundled keyboard, mouse, headset,
speaker, gamepad or generic-device silhouette. A user's chosen logo and card
background still take priority over automatic artwork.

The five initial catalogue models are Razer BlackShark V2 HyperSpeed, Logitech
PRO X2 SUPERSTRIKE, Ajazz AJ159 Apex, Aula F75 and soundcore Select 4 Go.
Their device images are original stylized illustrations (PNG), not manufacturer
product photos. The existing brand logos remain separate assets. Other devices
still appear with their Windows name and thumbnail or a type silhouette.

A card with no artwork first looks in the product database bundled with the
app: `public/product-images.json` and `public/products/<brand>/*.webp`, about
890 wireless mice, keyboards, headsets, earbuds, speakers and controllers
from 18 brands (Aula included), each picture taken from the brand's own site
and cut out to a transparent picture of the product alone (at most 256 px),
stored as lossless WebP: a quarter smaller than the PNGs it replaced, with
every pixel the same.

Of a product's pictures, a studio shot of the product by itself wins; a dock,
box or wrist rest standing apart from it (or joined only by a glow or cable)
is cut off, and adverts, screenshots and boxes are never used, so a product
the store shows only that way has no picture. Products in several colours
carry one picture per colour, matched to the colour by what the shot shows;
the card's palette button lists them so the card can show the colour the user
owns (the default is black). Pictures the app chose itself are chosen again
when a newer version brings a newer database; a picture the user imported is
never replaced.

`python scripts/build-product-db.py [brand ...]` rebuilds the database (about
an hour for all brands). It needs Pillow and NumPy, and rembg
(`pip install "rembg[cpu]"`, the isnet-general-use model) for the cut-outs;
without rembg it falls back to flooding plain light backdrops, which can eat
into a white product on white. A device name matches a product when every word that tells the
model apart is in the product's name, in order where they sit together; a
generic name ("Wireless Headset") matches nothing.

When the bundled database has no match, the card asks the brand's own site
for that model's product picture once and keeps it locally. The supported sites are Razer, Logitech,
soundcore, SteelSeries, Corsair and Turtle Beach, plus the Shopify stores of
HyperX, Audeze, Keychron, Pulsar, Lamzu, VXE, Glorious, Attack Shark,
Endgame Gear and Ajazz. A picture is kept only when every word that tells the
model apart appears in the product's name, and only when it comes from that
brand's own host. Every fetched picture, whether it arrives as JPEG, PNG or
WebP, is converted to PNG and kept in a local database at
`%LOCALAPPDATA%\Battery Hub\images` (`products/`, `logos/`, `index.json`); a
search that found nothing is retried after a week. Product photos remain the
property of their brands.

Brand marks in `public/brands/` and the catalogue illustrations in
`public/devices/` are PNG. The marks are the brands' own site icons or Simple
Icons (CC0), rendered to PNG; they identify the brand and remain its
trademarks.

To extend the offline catalogue, add an entry in `public/device-catalog.json`
and its original/licensed PNG in `public/devices/`. `hardwareIds` use hexadecimal
VID/PID pairs only when the pair identifies one model; `exactNames` are complete
device-name aliases. The Rust resolver in `devices/catalog.rs` validates unique
ids and aliases and records whether it matched hardware or a name. A shared
receiver id such as Aula `3554:FA09` must not be assigned an F75 illustration:
the receiver can be paired with other Aula models. The Aula reader queries the
keyboard's own model UUID and supplies the exact name when it can.

There are two hardware limits no application can remove:

- A battery percentage only exists when Windows has a battery property, the
  device publishes the standard BLE/HID battery service, or Battery Hub knows
  that model's vendor protocol.
- A generic USB receiver may expose only `2.4G Wireless Receiver`; its real
  peripheral model and marketing photo cannot be derived unless the receiver's
  vendor protocol or a verified local model catalogue supplies them.
- A USB HID product with no Bluetooth identity and no wireless marker is not
  automatically called wireless. Otherwise ordinary wired keyboards and mice
  would appear as false positives. Brand logos and exact product images are
  likewise only available when Windows provides a thumbnail or a verified
  local catalogue asset exists.

## Adding a device the readers do not know

Hardware that exposes no standard battery field still tends to publish the
state of charge as a plain byte in a vendor feature report. **Cihaz Ekle** in
the UI samples every HID report twice, keeps the bytes that stayed put and look
like a percentage, and offers them. The user recognises the real value, and only
that exact location — `VID:PID:usage page:report ID:byte offset` — is stored in
`%LOCALAPPDATA%\Battery Hub\devices.json` and read back on every poll.

Guessing is confined to this confirmed path: the automatic readers never invent
a percentage. To see what a scan finds without opening the UI:

```powershell
battery-hub.exe --scan-devices    # writes the candidates to diagnostics.log
```

## Tray behaviour

Closing the window **destroys WebView2** (no `hide()`). The Rust host stays in
the system tray with near-zero UI RAM; tray → **Göster** recreates the window.
Launching the app manually opens the dashboard and starts a scan; Windows
autostart (`--minimized`) and receiver-triggered launches stay tray-only.
The console window is suppressed via `windows_subsystem = "windows"` in
`src-tauri/src/main.rs`.

## Battery history, estimates and alerts

Everything here is worked out by the tray process, so it keeps going with the
window closed. Estimates are always labelled as estimates, and none is shown
until the device's own measured use supports it.

- **History.** Every device's level is kept for 30 days in
  `battery-samples.json`: a reading when the level or the cable changes, and
  otherwise every 15 minutes at most. Cards show the last 7 days as a
  sparkline; **Statistics** shows 7 or 30 days with the warning level marked.
  Time on the cable is drawn in blue, and a gap in the line is time nothing
  was read (asleep, off, the app not running).
- **Time left.** "Est. ≈ 1 d 11 h left" on the card, from the device's own
  rate of use. Before enough has been measured there is no estimate at all.
- **Evening reminder.** After 20:00, once a day, for a device that will not
  last until tomorrow evening by its usual hour-by-hour use over the last
  14 days (5 days of history needed).
- **Warning level per device.** Defaults by kind: mouse 20%, keyboard and
  gamepad 15%, headset and speaker 10%, other 20%. Each device's own level
  can be set in **Statistics**. The card, the overview and the toast all use it.
- **Charge toasts.** "Charging complete" (on by default) and an optional
  "80% reached" for anyone who unplugs early to spare the cell.
- **Battery health.** Hours of use per full charge are measured from every
  complete cycle that used at least 30 points over at least an hour. After
  4 such cycles spread over 30 days, recent cycles are compared with the
  first ones: "Capacity ≈ 91%". The product database may carry a maker's
  `ratedHours` to set beside the measurement. It is filled only from makers'
  own specifications, and none is guessed.
- **CSV export.** One device from **Statistics**, or all of them from
  **Settings → General**. Two files land on the desktop: every reading, and
  each device's current charge and measured cycles. They are standard CSV
  (comma-separated, dot decimals, UTF-8). In a Turkish-locale Excel, import
  them through Data → From Text/CSV.
- **Alert sounds.** Your own WAV, or one of the Windows sounds this machine
  has, for each of "charge complete" and "low battery".

## Playing games

- **Tray number.** The tray icon shows the lowest battery level. It is red
  when any device is below its own warning level and amber within 20 points
  of it, even when that device is not the lowest. The icon is drawn at the
  size the taskbar shows it (16, 20, 24 or 32 px, following the display
  scale) instead of being drawn at 32 px and shrunk, which blurred the
  digits. `cargo test dump_tray_icons -- --ignored` with
  `BATTERY_HUB_ICON_DUMP=<dir>` writes every size out as PNG.
- **Game mode.** While a full-screen game or a presentation runs (Windows'
  own "do not disturb" signal, `SHQueryUserNotificationState`), Battery Hub
  holds its toasts back. Low-battery warnings come when the game ends, and
  the evening reminder is not lost. Only a device at 5% or below gets a word
  in, as a short, silent toast. **Settings → Alerts → Game mode** turns this
  off.
- **Shortcut.** Ctrl+Alt+B opens and closes the battery card from anywhere.
  **Settings → General → Shortcut** sets another combination or turns it
  off. A combination Windows will not give (another app holds it) is refused
  and the previous one stays.
- **Xbox Game Bar.** A Game Bar widget would have to be a separate UWP app.
  See [docs/game-bar-widget.md](docs/game-bar-widget.md) for what it would
  take.

## Device settings

Clicking a device's picture, or its DPI badge, opens **Device settings**. It
shows only the sections that device has actually answered for:

- **Mouse.** DPI stages, report rate and Logitech HITS analog buttons, read
  back from the mouse. These are Logitech HID++ and Ajazz settings proven on
  hardware, plus Razer's, built from its published protocol, behind
  **Experimental device support**.
- **Firmware.** The version the vendor protocol reports: Logitech HID++
  `0x0003`, for example `MPM 42.00.B0011`. It also appears on the card and in
  the local API. A device whose protocol does not report a version shows
  none.
- **Audio output** (headsets). When the headset comes on, Windows' default
  output switches to it. Once it has been gone for two polls, the output
  goes back to the previous one, unless you changed the output yourself in
  the meantime. The output is matched by the model's name, so Windows'
  "BlackShark V2 HS 2.4" matches a BlackShark V2 HyperSpeed. If the names do
  not line up, pick the output from the list. This is off by default. Windows
  has no documented way to set the default output, so Battery Hub uses the
  same undocumented interface (`IPolicyConfig`) as SoundSwitch and
  EarTrumpet. If a Windows update breaks it, only this feature stops.

**Headset and keyboard settings** (sidetone, EQ, auto-off, sleep timer, RGB)
are not offered. The headsets and keyboards Battery Hub reads speak protocols
it only knows battery queries for: Razer, Aula, Ajazz and the SteelSeries,
Corsair, HyperX and Logitech headset families. Setting anything else would
mean sending commands no one has verified on that hardware. The settings
window is built so such a section can be added once a protocol is
documented and tested.

**Community catalogue.** A device taught through **Add device** can be shared
from its row (**Share**), in builds that know the report relay. The exact
JSON that will be sent is shown first: the confirmed location
(`VID:PID:usage page:report ID:byte offset`, interface, usage, maximum) and
the name you gave the device. No serial number, device path or reading is
included, and nothing is sent until you press **Send**.

## Local API and command line

**Settings → General → Local API** starts a small server inside the tray
process. It is off by default, listens on `127.0.0.1` only (port 47821 unless
you choose another), and keeps running with the window closed.

| Request | Answer |
|---------|--------|
| `GET /devices` | The current state as JSON (below) |
| `WS /events` | The same JSON on connect, then again whenever anything but the time changes; pinged every 30 s |

Access rules:

- The `Host` header must be `127.0.0.1:<port>` or `localhost:<port>`. This
  stops a web page from reaching the API through DNS rebinding.
- Requests from a web page on another origin, including `Origin: null`, are
  refused unless they carry the token.
- With a **token** set, every request needs it, as `Authorization: Bearer
  <token>` or `?token=<token>`. Only requests that carry the token receive
  CORS headers.

A browser-based client, such as an OBS browser source or a local HTML file,
therefore needs a token.

```json
{
  "schema": 1,
  "app": "battery-hub",
  "version": "0.3.37",
  "updatedAt": 1791300000000,
  "lowest": 42,
  "devices": [
    {
      "id": "model:logitech:proxsuperlight2",
      "name": "Logitech PRO X SUPERLIGHT 2",
      "brand": "Logitech",
      "kind": "mouse",
      "connected": true,
      "percent": 42,
      "charging": false,
      "full": false,
      "low": false,
      "lowThreshold": 20,
      "estimatedMinutesLeft": 2160,
      "transport": "2.4 GHz"
    }
  ]
}
```

- `schema` changes only when a field changes meaning or goes away. New
  fields can appear without a new `schema`.
- `id` stays the same for a device across polls, restarts and moves between
  its cable and its dongle.
- `kind` is one of `mouse`, `keyboard`, `headset`, `speaker`, `gamepad` or
  `device`.
- `percent` is `null` when the device is connected but its level cannot be
  read. It is never guessed.
- `low` means below the device's own `lowThreshold`, the same test the toast
  uses.
- `estimatedMinutesLeft` is an estimate from the device's own measured use.
  It is `null` until enough use has been measured, and while the device
  charges.
- `lowest` is the lowest `percent` of all devices, or `null`.

**Command line.** `battery-hub.exe --json` reads every device once, prints the
same JSON and exits, without starting the tray. It does not load the history,
so `estimatedMinutesLeft` is `null` and `lowThreshold` is the default for the
kind of device.

```powershell
battery-hub.exe --json > state.json
(battery-hub.exe --json | ConvertFrom-Json).lowest
```

### Examples

**Rainmeter.** A meter showing the lowest level (WebParser, polled every
60 s):

```ini
[MeasureBattery]
Measure=WebParser
URL=http://127.0.0.1:47821/devices
RegExp=(?siU)"lowest":(\d+)
UpdateRate=60
StringIndex=1

[MeterBattery]
Meter=String
MeasureName=MeasureBattery
Text=Battery %1%
```

**OBS.** A browser source pointing at a local HTML file. A local file is a
browser page, so it needs the token:

```html
<div id="b" style="font: 600 28px system-ui; color: white"></div>
<script>
  const ws = new WebSocket("ws://127.0.0.1:47821/events?token=YOUR_TOKEN");
  ws.onmessage = (e) => {
    const s = JSON.parse(e.data);
    b.textContent = s.devices.map((d) => `${d.name} ${d.percent ?? "—"}%`).join("  ·  ");
  };
</script>
```

**Stream Deck.** In a plugin built with the Stream Deck SDK (Node.js), poll
the API and set the key title:

```js
const res = await fetch("http://127.0.0.1:47821/devices");
const { devices } = await res.json();
const mouse = devices.find((d) => d.kind === "mouse");
await action.setTitle(mouse?.percent != null ? `${mouse.percent}%` : "—");
```

**Home Assistant.** The API answers on this PC only, so Home Assistant
running on another machine cannot call it. Let this PC push to a Home
Assistant webhook instead, for example every 5 minutes from Task Scheduler:

```powershell
$state = Invoke-RestMethod http://127.0.0.1:47821/devices
Invoke-RestMethod -Method Post -ContentType application/json `
  -Uri http://homeassistant.local:8123/api/webhook/battery-hub `
  -Body ($state | ConvertTo-Json -Depth 4)
```

```yaml
template:
  - trigger:
      - platform: webhook
        webhook_id: battery-hub
        local_only: true
    sensor:
      - name: "PC lowest battery"
        unit_of_measurement: "%"
        device_class: battery
        state: "{{ trigger.json.lowest }}"
```

## Phone notifications

**Settings → Alerts → Phone notifications** sends the alerts you choose (low
battery, charging complete, the evening reminder) to your phone through
[ntfy](https://ntfy.sh) or [Pushover](https://pushover.net). The tray process
sends them, so they keep working with the window closed and during a game.
The ntfy topic and the Pushover keys are stored in **Windows Credential
Manager** ("Battery Hub/…"), not in the settings file. The settings panel can
store or clear them but never shows them again. **Send test** reports
whether the message got through and, if not, why.

An ntfy topic on the public server is readable by anyone who knows its name.
Pick a long random one, or point **Server** at your own ntfy.

## Updates

Battery Hub checks GitHub Releases for a new version once a day, from the tray
process, so the check runs with the window closed too. A new version is
announced with a notification and nothing is installed without asking:
**Settings → General → Updates** has the daily-check switch, a **Check now**
button and, when an update exists, **Update and restart**. The update is the
NSIS installer, and it is verified against the public key in
`tauri.conf.json` before it runs. A portable copy, or one installed with
`scripts/install`, cannot replace itself in place. It shows a link to the
download page instead.

## Device reports

**Settings → General → Device report** saves a JSON report of what Battery Hub
saw: device names, USB ids and HID layouts, with no serial numbers, device
paths or Bluetooth addresses. In builds that know the report relay, the button
can also send the report to the developer once you confirm. The relay is a
small Cloudflare Worker (`scripts/report-relay/`) that keeps the Discord
webhook to itself, checks each report's shape and size, and rate-limits
senders. The executable holds only the relay's address.

## Vendor IDs

`src-tauri/src/devices/hid.rs` holds the VID/PID table for the vendor-specific
readers. The generic readers need no table.

## Icons

`src-tauri/icons/` is generated from `app-icon.png` (1024×1024, transparent):

```bash
npm run icon                    # tauri icon app-icon.png (full set)
python scripts/make-icons.py    # then rebuild the Windows sizes
```

The second step matters: the artwork is a tall battery, so a plain square
downscale leaves a sliver at 16x16 — the size Task Manager, the tray and the
title bar use. `make-icons.py` gives those sizes their own square crop and
keeps the whole device for 48 px and above.

## Develop

```bash
npm install
npm run tauri:dev
```

Tests:

```bash
cargo test --manifest-path src-tauri/Cargo.toml          # Rust
npm test                                                 # frontend (Vitest)
python -m unittest discover -s scripts -p "test_*.py"   # charge rule, Python side
node --test scripts/report-relay/worker.test.mjs         # report relay
```

The Rust side is split by job: `poll.rs` runs the reader loop, `charge.rs`
judges charging claims, `history.rs` keeps full-charge and runtime records,
`notify.rs` raises toasts, `tray.rs` owns the tray icon and windows,
`store.rs` the settings stores, `report.rs` device reports and `commands.rs`
the remaining WebView commands. Under `devices/`, `poll.rs` runs every reader,
`merge.rs` folds their answers into one card per device and `reading.rs` holds
the types they share.

## Build (Windows)

```bash
npm install
npm run tauri:build
```

| Artifact | Path |
|----------|------|
| Portable `.exe` | `src-tauri/target/release/battery-hub.exe` |
| NSIS setup | `src-tauri/target/release/bundle/nsis/Battery Hub_0.2.4_x64-setup.exe` |

Add `"msi"` to `bundle.targets` in `src-tauri/tauri.conf.json` for a WiX MSI as
well. Build on **Windows** — WSL alone cannot produce a native WebView2 binary.

## Code signing

The certificate is machine-specific, so it is kept out of `tauri.conf.json`.
Copy the template and fill in your own thumbprint:

```bash
cp src-tauri/tauri.local.conf.json.example src-tauri/tauri.local.conf.json
```

```bash
npm run tauri:build:signed   # merges the local config, signs the installer
npm run sign                 # signs the portable battery-hub.exe
```

`npm run tauri:build` still produces an unsigned build, so cloning and building
this repo works without any certificate. The extra `npm run sign` pass exists
because Tauri signs the executable before packing it into the installer and then
restores the unsigned original on disk.

A self-signed certificate is only trusted where it has been imported into
`Cert:\CurrentUser\Root`. It removes the "Unknown publisher" prompt on that
machine; it does **not** clear Microsoft Defender SmartScreen elsewhere, because
SmartScreen scores publisher reputation, not the mere presence of a signature.
For distribution, use an OV/EV certificate from a public CA — an EV certificate
is what clears SmartScreen from day one.

## Building with Smart App Control on

Smart App Control blocks unsigned executables, and it blocks them during the
build too: `cargo build` on Windows dies partway through because the build
scripts it compiles (`serde_json`, `camino`, …) and the proc-macro DLLs it loads
are themselves unsigned and brand new. SAC has no allowlist, exclusions do not
apply to it, and it can only ever be turned off — never back on.

Signing does **not** clear it, and no certificate store does either. SAC runs a
fixed policy — `VerifiedAndReputableDesktop` — that consults Microsoft-anchored
roots and its cloud reputation service, and never looks at the machine's own
trust stores. A self-signed certificate validates at signing level 1 with
`VerificationError = 18` whether it sits in `CurrentUser\Root`,
`LocalMachine\Root`, or both; importing it into the machine stores was tried and
changed nothing.

What actually lets a fresh build through is the cloud verdict, and that takes a
few minutes to arrive. Retry the launch every 30 seconds for up to twenty —
each attempt on the *same* file, because a new binary restarts the clock, and
rebuilding or re-signing between tries is why this looks like a permanent block
when it is not. Sign anyway: the signature is what the reputation service ends
up attaching its verdict to.

Build where SAC is not enforcing — WSL cross-compiles to Windows — then sign:

```bash
# WSL, from src-tauri/
cargo build --release --target x86_64-pc-windows-gnu \
            --bin battery-hub --features tauri/custom-protocol
```

```powershell
scripts\sign-portable.ps1 -ExePath ...\battery-hub.exe
```

Two things that are easy to get wrong here:

- **`--features tauri/custom-protocol` is not optional.** Without it the binary
  serves the UI from `devUrl` instead of the assets compiled into it, and the
  window opens on "this page can't be reached". `npm run tauri:build` passes the
  feature for you; a bare `cargo build` does not.
- The GNU target cannot link the `cdylib`, so build the `--bin` target on its
  own, and copy `WebView2Loader.dll` from the target directory next to the exe.

## Building in Docker

The GNU target links with mingw and never touches a Windows toolchain, so the
whole build runs on Linux — which makes a container a usable build box for a
Windows-only app, and a reproducible one:

```bash
docker build -f docker/Dockerfile --target artifact --output out .
```

That leaves `battery-hub.exe` and `WebView2Loader.dll` in `./out`. Both still
need signing on Windows afterwards, and signing does not get them past Smart
App Control — see the section above for what does.

`--target test` runs clippy against the Windows target instead of emitting the
binary, which is the useful thing to put in CI.

What the container cannot do is **run** the result. The app wants a desktop
session for its WebView2 window and its tray icon, and direct HID and Bluetooth
access to the receivers whose batteries it reads. Containers give it none of
those, and the hardware in question is plugged into the host anyway. Docker is
a build box here, not a test bench.

## Installing

`npm run tauri:build` produces the NSIS installer — but not on a machine where
Smart App Control is enforcing, because the Windows-side `cargo build` it runs
dies on its own unsigned build scripts. `scripts/installer/installer.nsi` is the
same installer as a standalone script, so it can be built from the cross-
compiled binary with the NSIS that Tauri already caches:

```powershell
makensis installer.nsi     # %LOCALAPPDATA%\tauri\NSIS\makensis.exe
scripts\sign-portable.ps1 -ExePath ".\Battery Hub_0.2.4_x64-setup.exe"
```

Sign the installer as well as the executable inside it — SAC judges each file on
its own, and that cuts both ways: a signed installer of its own can be allowed
while the application it lays down is still refused. That is why the install
step keeps the previous `battery-hub.exe` as `onceki-battery-hub.exe`; without
it, installing a build SAC will not run leaves the machine with no working copy.

`scripts/install/` does the same job in plain PowerShell, for the times a fresh
installer is still waiting on its verdict. Copy the signed `battery-hub.exe`,
`WebView2Loader.dll` and the four files from that directory into one folder and
run `Kur.cmd`. It installs to `%LOCALAPPDATA%\Battery Hub`, creates the Start
Menu entry and the Add/Remove Programs entry, and drops `Kaldir.cmd` next to
the binary for uninstalling. Neither script touches `devices.json` or the
settings store.

SAC asks its cloud service per file, so anything freshly built is refused until
the verdict lands — observed at three to four minutes, and worth waiting twenty
before concluding anything. Leave half a minute between attempts and keep them
on one unchanged file.

The block itself says nothing useful: `Start-Process` reports only "Application
Control policy has blocked this file" (os error 4551). The reason is always in
the event log, and event 3089 carries the signing level and the verification
error that name it:

```powershell
Get-WinEvent -LogName 'Microsoft-Windows-CodeIntegrity/Operational' |
  Where-Object { $_.Id -in 3033, 3077, 3089 }
```

## Running under Smart App Control without building anything

`scripts/hid-probe.py` reads HID devices through Windows' own signed
`hid.dll` / `setupapi.dll` via ctypes. It loads no native code of its own, so it
runs under Smart App Control as-is — useful precisely when a freshly compiled
probe would be blocked.

`scripts/battery-watch.py` takes that opening further. Where SAC has turned
itself on, no new `battery-hub.exe` can run at all, and there is no free way
around that: the block is on loading new native images, and a self-signed
certificate never satisfies the policy. Interpreted code is not gated, so this
script speaks the same two vendor frames the Rust readers speak and runs
`judge_charge()` through `scripts/charge_rules.py`. What it prints is
what the panel would show:

```
python scripts/battery-watch.py                  # every 8 seconds, forever
python scripts/battery-watch.py 8 --count 24     # a bounded run
python scripts/battery-watch.py 30 --raw         # with the frames

22:47:31  Aula / Compx keyboard    100%   on battery
22:47:31  Ajazz mouse               92%   not charging (device says charging)
```

It covers the two 2.4 GHz devices with vendor frames — Aula/Compx keyboards and
Ajazz mice. Logitech speaks HID++, and Razer and Soundcore have protocols of
their own; none of those are reimplemented.

The charge thresholds live in one place, `src-tauri/charge-rules.json`: `build.rs`
compiles them into the app and `scripts/charge_rules.py` reads them at start.
`src-tauri/charge-cases.json` holds scenarios that both the Rust tests and
`python -m unittest discover -s scripts -p "test_*.py"` run, so the two
implementations cannot drift apart unnoticed.

```powershell
python scripts\hid-probe.py --list   # every HID collection, with report sizes
python scripts\hid-probe.py          # the Aula battery + uuid frame
```

## Optional: restart when the receiver is re-plugged

```powershell
scripts\device-trigger\Install-DeviceTrigger.ps1
```
