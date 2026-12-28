# Battery Hub

Multi-brand wireless battery monitor for Windows (Tauri 2 + React).

Created and maintained by **AxthrowA**. Source ownership and third-party asset
notes are in [COPYRIGHT.md](COPYRIGHT.md).

## Install

Download `Battery.Hub_<version>_x64-setup.exe` (or the `-portable.exe`,
which runs without installing but does not update itself) from the newest
[GitHub release](https://github.com/Axthrowa/battery-hub-releases/releases) and run it.
Installed copies look for new versions once a day, offer them, and install
one only when you agree and its signature checks out (Settings → General →
Updates). Building from
source, signing and Smart App Control are covered in [RELEASE.md](RELEASE.md).

The panel speaks Turkish, English, German, Spanish and Russian
(Settings → General → Language). The German, Spanish and Russian texts are
new; corrections from native speakers are welcome.

## The dashboard

The redesigned dashboard puts connection state and battery alerts first, with
clear device cards, a fixed refresh/add toolbar, and seven distinct layouts:
Classic, Glass, Studio, Compact, Mosaic, Signal and Folio. The smaller overview leaves more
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
| `devices/razer.rs` | Razer BlackShark V2 HyperSpeed — vendor HID over the HyperSpeed dongle; Razer mice and keyboards over the OpenRazer protocol (not yet tried on that hardware) |
| `devices/logitech.rs` | Logitech HID++ `0x1004` / `0x1000` on the USB receiver or the mouse's own cable |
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
brand's own site or the image host its shop uses. A brand without a bundled
mark gets its logo from Wikimedia Commons or Wikipedia. Every fetched picture,
whether it arrives as JPEG, PNG or WebP, is converted to PNG and kept in a
local database at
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

## Arranging, pinning and hiding cards

Drag a card by any empty part of it to move it; Esc puts it back. With the
keyboard, `Alt` and an arrow key move the card that has the focus. The tray card
and the mini HUD follow the same order, a new device comes last, and backups
carry the order.

Each card has a pin and a hide button. Pinned cards come first and are arranged
among themselves; unpinning puts a card back where it was. A hidden card moves to
**Hidden devices** under the grid, where **Show** brings it back. Hiding is
meant for a device you do not care about, so it goes further than the panel:
the tray icon, its tooltip, the tray card and every notification (low battery,
charge complete, 80%, the evening reminder and phone notifications) leave it
out. The device is still read and recorded, and the local API still lists it.

## Keyboard and screen readers

Everything can be reached with the keyboard and shows a focus ring when it is.
Dialogs take focus when they open, keep Tab inside, close with Esc and hand
focus back to what opened them. The settings tabs move with the arrow keys,
Home and End; the colour menu with the arrow keys; a picture being placed with
the arrow keys (Shift for bigger steps) and + / - to zoom; a card with `Alt`
and an arrow key, which also announces its new place. Cards are labelled
by device name, switches announce their state, and the icon-only buttons say
what they do.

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
  otherwise every 15 minutes at most. The file is written every 6 hours and
  when the app closes, so a crash or a power cut can cost the last few hours
  of readings. Cards show the last 7 days as a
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
  them through Data → From Text/CSV. The `key` column holds the same id as
  the local API.
- **Alert sounds.** Your own WAV, or one of the Windows sounds this machine
  has, for each of "charge complete" and "low battery".

## Smart plug

**Settings → Alerts → Smart plug** sends a JSON POST to the addresses you
choose (one per line, up to 5) for the events you tick: 80%, fully charged,
low battery, device connected, device disconnected. An address can be a Home
Assistant webhook or a Shelly or Tuya bridge, so the plug can switch the
charger off; Battery Hub cannot stop a charge by itself.

- The body is `{app, event: "eighty" | "full" | "low" | "connected" |
  "disconnected", device, id, percent, atMs}`. A device counts as
  disconnected after it is missing from two polls in a row. `id` is the one
  of the [local API](#local-api-and-command-line).
- Muting a device, game mode and a snooze hold back toasts, not these
  requests.
- With an optional signing secret (also in Credential Manager), every request
  carries `X-BatteryHub-Signature: sha256=<hex>`, the HMAC-SHA256 of the raw
  body, so the receiver can check the request came from this PC.
- Only `https://` addresses are called, or `http://` ones on this network,
  with no credentials in the address, no redirects and a 10 s timeout. An
  `http://` address is called directly, not through the PC's proxy.
- "This network" is this PC and the network it is on: a private IP (such as
  `192.168.x.x` or `10.x.x.x`, or `fc00::/7`), a loopback IP (`127.x.x.x`,
  `::1`), a link-local IP (`169.254.x.x`, `fe80::/10`), a bare name, or a
  `.local`, `.lan`, `.home.arpa` or `.internal` name. Every other address
  counts as the internet, also `100.64.x.x` and `*.ts.net` (Tailscale),
  `.home`, `.localdomain` and `fritz.box`: use `https://` or the private IP.
- The address works like a password (whoever has it can switch the plug), so
  it is kept in **Windows Credential Manager**, not in the settings file. Settings
  shows only whether one is saved. A plain `http://` address outside this
  network cannot be saved. When a call fails, **Test** and the diagnostics log
  name the host, not the whole address.

## Home Assistant over MQTT

**Settings → Alerts → Home Assistant (MQTT)** publishes to an MQTT broker,
so Home Assistant on another machine finds every device by itself through MQTT
discovery: a battery sensor (`%`) and a charging sensor per device, named after
the device and keyed by the local API's persistent `id` (lower case, with `_`
for anything but letters and digits).

- Off while the broker address is empty. The password is kept in Windows
  Credential Manager.
- Without TLS only a broker on this network is called (the same rule as for
  the [smart plug](#smart-plug)), and Settings warns that the password then
  crosses the network in the clear. Anything else needs TLS (port 8883 by
  default).
- Topics: `homeassistant/sensor/battery_hub_<id>/battery/config`,
  `homeassistant/binary_sensor/battery_hub_<id>/charging/config` and the state
  `battery-hub/<id>/state` = `{"percent": 42, "charging": false}`, all
  retained. `percent` is `null` when the level cannot be read.
- A state is sent when it changes and at least every 5 minutes. Each send
  connects, publishes and disconnects; Home Assistant marks a device
  unavailable after 15 minutes without one.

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
- **Game profiles.** **Settings → Games** gives the mouse a polling rate
  and DPI of each game's own while it runs, and the desktop settings back
  when it ends. It is off by default.
  - **Rates and DPI.** Each game gets its own rate (4000 Hz by default) and,
    optionally, DPI. A mouse without that rate gets the nearest lower rate
    it offers, and the DPI is snapped to what it accepts.
  - **Desktop settings.** After a game the mouse goes to the chosen desktop
    rate and DPI, or back to what it had. A game that changed only the rate
    leaves the DPI alone. On Ajazz mice, where each stage has its own DPI,
    the game's DPI goes into the stage the mouse was last read on, and that
    stage gets its own DPI back. A rate chosen during a game is replaced
    when the game ends. So is a DPI, if the game changed the DPI or a
    desktop DPI is set.
  - **Automatic detection.** A program run from a game library counts as a
    game, with the automatic profile, and is listed under "Detected games".
    The libraries are Steam, Epic, Riot, Battle.net, Xbox, Ubisoft, EA,
    GOG and Rockstar. Launchers, updaters, crash reporters and anti-cheat
    do not count. "Customize" gives a detected game its own row, and
    "Not a game" stops it from being detected again.
  - **Timing.** The game must stay in front for 3 s, so a launcher flash
    does not count. Alt-tab keeps the game's rate. The rate goes back 10 s
    after the game exits, so a game that restarts itself keeps it.
  - **Safety.** The old rate is saved before the first write. A clean quit
    restores it, and so does the next launch after a crash. A mouse whose
    settings may not be written (see [Device settings](#device-settings)) is
    left as it is. If a mouse cannot be restored, Battery Hub tries again at
    the next launch, at the end of the next game, or when the game, read-only
    or experimental setting changes. A setting you choose here before then
    stays.
  - **Detection.** The program in front comes from Windows' foreground
    event (`SetWinEventHook`), and a game's exit from a wait on its process
    handle. Nothing is scanned, and the game is only asked its file name.
  - **Match warning.** As a game starts, every device that will not last
    the game's match length gets a toast, before the game goes full screen.
    The overview shows the running game and those devices.
  - **Estimates.** The estimate uses the drain learned at that polling rate.
    A rate not learned yet borrows the nearest learned one and says so.
- **Mini HUD.** **Settings → Appearance → Always-on-top mini HUD** opens a
  small window with one line per device. It stays on top, also over
  borderless full-screen games, and can be dragged anywhere; the spot is
  remembered. Its opacity is adjustable from 30% to 100%.
  While a device charges, the bolt in its battery blinks and the fill climbs,
  as on its card in the main window.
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
  back from the mouse. The Logitech HID++ and Ajazz protocols were proven on
  hardware, but the way settings are written to both was reworked in this
  release and has not been tried on a mouse again. Razer's is built from its
  published protocol and sits behind **Experimental device support**. An
  Ajazz-type mouse Battery Hub has no limits for shows its settings but
  cannot be changed.
- **The mouse's own profile.** Setting DPI or report rate takes a Logitech
  mouse out of the profile in its own memory. **Return to the mouse's own
  profile** gives it back, and Battery Hub stops re-applying its values.
- **Headset settings.** Razer headsets show the settings they answer for:
  equalizer, sidetone, noise cancelling, microphone, do not disturb, auto
  power-off and the dongle's light.
- **Firmware.** The version the vendor protocol reports: Logitech HID++
  `0x0003`, for example `MPM 42.00.B0011`. It also appears on the card and in
  the local API. A device whose protocol does not report a version shows
  none. When Logitech G HUB has an update ready, it can be started here: a
  Windows dialog names the device, the installed and the new version, and
  nothing starts before you press OK there. G HUB does the installing.
- **Audio output** (headsets). When the headset comes on, Windows' default
  output switches to it. Once it has been gone for two polls, the output
  goes back to the previous one, unless you changed the output yourself in
  the meantime. The output is matched by the model's name, so Windows'
  "BlackShark V2 HS 2.4" matches a BlackShark V2 HyperSpeed. If the names do
  not line up, pick the output from the list. This is off by default. Windows
  has no documented way to set the default output, so Battery Hub uses the
  same undocumented interface (`IPolicyConfig`) as SoundSwitch and
  EarTrumpet. If a Windows update breaks it, only this feature stops.

When Battery Hub keeps its hands off:

- **Read-only.** **Settings → General → Device support → Never change device
  settings** stops every settings write: DPI, report rate, headset settings
  and game profiles. Battery levels are still read.
- **G HUB or Synapse is running.** Logitech settings are refused while G HUB
  runs, and Razer settings while Synapse runs. Game profiles leave that mouse
  alone too. Quit the app, also from the tray, and try again.
- **G HUB is installing firmware.** Battery Hub opens no Logitech device and
  changes none of their settings until the settings window sees the update
  end. A level that G HUB or Windows reports may still show. With that window
  closed it takes 10 minutes from when the update was started or last seen
  running. An update started in G HUB itself is noticed only while that
  device's settings window is open here.
- **Razer models outside the verified list.** Mice and keyboards OpenRazer
  does not name a battery query for are asked only with **Experimental device
  support** on. That now goes for their battery level too, not only for their
  settings.

**Other headsets and keyboards** get no such settings (sidetone, EQ,
auto-off, sleep timer, RGB). Battery Hub only knows battery queries for Aula
and Ajazz keyboards and for the SteelSeries, Corsair, HyperX and Logitech
headset families. Setting anything else would mean sending commands no one
has verified on that hardware. The settings window is built so such a section
can be added once a protocol is documented and tested.

**Community catalogue.** A device taught through **Add device** can be shared
from its row (**Share**), in builds that know the report relay. The exact
JSON that will be sent is shown first: the confirmed location
(`VID:PID:usage page:report ID:byte offset`, interface, usage, maximum) and
the name you gave the device. No serial number, device path or reading is
included, and nothing is sent until you press **Send**. The relay adds a
sender tag: a keyed hash of the sending network (`/24` for IPv4, `/64` for
IPv6), not of the address. It cannot be turned back into either. Everyone in
one network counts once, and so does one person sharing the same device again.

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
  refused unless they carry the token. So are requests the browser marks
  `Sec-Fetch-Site: cross-site` or `same-site`, such as an `<img>` or
  `<script>` tag on another site, which send no `Origin`. Native clients
  (Rainmeter, Stream Deck, scripts) do not send that header.
- With a **token** set, every request needs it, as `Authorization: Bearer
  <token>` or `?token=<token>`. Only requests that carry the token receive
  CORS headers. The token is kept in Windows Credential Manager and shown
  only once, when you make it; copy it then, or make a new one.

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
  its cable and its dongle. Where only a Bluetooth address or a Windows
  endpoint id tells a device apart, `id` is a hash of it and the kind of
  device: `id:h0123456789abcdef:Mouse`. A device that Windows names after its
  Bluetooth address gets such an id too, and `name` has `…` in place of the
  address. The hash uses a random salt kept in Windows Credential Manager, so
  it differs on every PC. All other ids go out as they are, also those of USB
  receivers (`id:receiver:…`) and of the PC's own battery.
- `kind` is one of `mouse`, `keyboard`, `headset`, `speaker`, `gamepad` or
  `device`.
- `percent` is `null` when the device is connected but its level cannot be
  read. It is never guessed.
- `low` means below the device's own `lowThreshold`, the same test the toast
  uses.
- `estimatedMinutesLeft` is an estimate from the device's own measured use.
- `confidence` (0-100) is how far `percent` can be believed, from what the
  level does: a fall too steep for a device off the cable, or two sources that
  disagree, lowers it. Below 50 the card says so, and `low`, the toast and the
  tray ignore that level.
  It is `null` until enough use has been measured, and while the device
  charges.
- `lowest` is the lowest `percent` of all devices, or `null`.

**Command line.** `battery-hub.exe --json` reads every device once, prints the
same JSON and exits, without starting the tray. It does not load the history,
so `estimatedMinutesLeft` is `null`, `lowThreshold` is the default for the
kind of device, and `id` is the `id:…` form for every device Windows gives an
id, also where the API names the model (`model:…`). It runs apart from the
tray, so it does not know that G HUB is installing firmware: do not run it
during an update.

```powershell
battery-hub.exe --json > state.json
(battery-hub.exe --json | ConvertFrom-Json).lowest
```

### Stream overlay

`GET /overlay` is a ready-made widget for an OBS browser source. It is a
transparent page with one row per device, in AxthrowA's dark and neon look.
It updates itself over `/events`. Query options:

- `kinds=mouse,headset` shows only those kinds.
- `low=1` shows only devices below their warning level; they pulse.
- `layout=row` puts the devices in a single row.
- `token=…` passes the API token, when one is set.

The page carries a strict Content-Security-Policy. It may connect only back
to this server, and device names reach it as text, never as markup.

### Examples

Ready-made packages for Rainmeter and Stream Deck are in
[`integrations/`](integrations/README.md). The snippets below show the idea.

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

## What leaves this PC

**Settings → General → What leaves this PC** lists every connection Battery
Hub can make: the update check (GitHub), the signed device-location catalog
(GitHub, once a day, in a build with a [catalog key](#device-location-catalog)),
product pictures and brand logos (only for a device or brand without a bundled
picture: the maker's site and the image and search services of its shop, such as
Shopify, and for a missing logo Wikimedia Commons and Wikipedia), phone alerts
(ntfy.sh or your own ntfy server, or Pushover), the smart-plug webhook and the
Home Assistant broker (all three only if you set them up), and device reports
(only when you press Send). **Offline mode** stops
all of them at once; nothing is sent over the network until you switch it off.
The local API is not affected, because it only listens on this PC.

An ntfy topic on the public server is readable by anyone who knows its name.
Pick a long random one, or point **Server** at your own ntfy
(`https://`, or `http://` on this network; nothing is sent to any other
address).

## Backup

**Settings → General → Backup** saves the settings, logos, card pictures,
backgrounds and taught devices in one JSON file on the desktop. Passwords,
keys, tokens, the ntfy topic and the smart-plug addresses are not in it; they
stay in Windows Credential Manager.

**Restore from backup…** first shows what would change and restores only when
you agree. The file is laid over what is here: a setting or picture it does not
have stays, and taught devices are added. These stay as they are on this PC:

- the ntfy server and the phone channel, the MQTT broker, port, TLS and user,
  the smart-plug events, the local API's switch and port, and offline mode;
- read-only mode, experimental device support, start with Windows, the
  shortcut and the daily update check;
- whether game profiles and automatic detection are on. The game list itself
  is restored.

## Device-location catalog

Battery bytes other people taught (**Cihaz Ekle**, then **Share**) reach
everyone without a new release: once they are checked by hand they go into
`catalog/device-locations.json`. This works once the catalog key is set up, a
key used for nothing but the device files (RELEASE.md, "Catalog key"); a build
without it downloads nothing here. Each release then signs the file with that
key, and the app downloads it once a day and uses it only if the signature
checks. A file older than the one shipped with the app or the last one it read
is refused. The file holds data only (ids, report, offset, maximum, a name);
anything else in it is refused. An entry is used only while that hardware is
plugged in, and never for a device you taught yourself or one a dedicated
reader covers.

## Updates

Battery Hub checks GitHub Releases for a new version once a day, from the tray
process, so the check runs with the window closed too.

- **Manifest.** The manifest is read through `api.github.com`; see
  RELEASE.md for why.
- **Download.** The installer is downloaded with a short connect timeout
  and retried, and the download shows its progress.
- **Checking by hand.** Clicking the version in the dashboard's footer checks
  at once, and so does **Check for updates** on the tray card. A new version is
announced with a notification and nothing is installed without asking:
**Settings → General → Updates** has the daily-check switch, a **Check now**
button and, when an update exists, **Update and restart**. The update is the
NSIS installer, and it is verified against the public key in
`tauri.conf.json` before it runs. It runs without a window, and the app comes
back in the tray. The first start of a new version shows once what it brought
(after the game, if one is running); **What's new in this version** in the same
section shows it again. A portable copy, or one installed with
`scripts/install`, cannot replace itself in place. It shows a link to the
download page instead.

## Device reports

**Settings → General → Device report** saves a JSON report of what Battery Hub
saw: device names, USB ids, HID layouts, and battery levels and use (per game
too), with no serial numbers, device paths or Bluetooth addresses. It also
lists makers' companion apps that are running, and the last 400 HID frames
Battery Hub exchanged with your devices, so a device that does not answer shows
what it was asked and what came back. The names of paired Bluetooth devices,
of devices you taught and of audio outputs, which often hold a person's name,
are left out unless you tick **Include paired Bluetooth device names**. That is
off each time, and Settings shows the whole report before it is saved or sent.
The assistant's report button saves the report without those names straight to
the desktop and sends nothing. In builds that know the report relay, the button
in Settings can also send the report to the developer once you confirm. The relay is a
small Cloudflare Worker (`scripts/report-relay/`) that keeps the Discord
webhook to itself, checks each report's shape and size, and rate-limits
senders. The executable holds only the relay's address.

## For developers

The sections below are for building and changing Battery Hub. Signing, Smart
App Control, Docker builds and hand-made installers are in
[RELEASE.md](RELEASE.md).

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
`store.rs` the settings stores, `report.rs` device reports,
`game_profile.rs` the per-game polling rate (its decision is the pure
`step()`), `game_watch.rs` the foreground and exit watching it relies on, and
`commands.rs` the remaining WebView commands. Under `devices/`, `poll.rs` runs every reader,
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
| NSIS setup | `src-tauri/target/release/bundle/nsis/Battery Hub_<version>_x64-setup.exe` |

Add `"msi"` to `bundle.targets` in `src-tauri/tauri.conf.json` for a WiX MSI as
well. Build on **Windows** — WSL alone cannot produce a native WebView2 binary.

## Optional: restart when the receiver is re-plugged

```powershell
scripts\device-trigger\Install-DeviceTrigger.ps1
```
