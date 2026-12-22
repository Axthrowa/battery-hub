# Integrations

Both read Battery Hub's local API, so turn it on first: **Settings → General →
Local API**. Neither sends anything off this PC.

## Rainmeter (`rainmeter/BatteryHub`)

Shows the lowest level and up to four devices, refreshed every 30 s.

1. Copy the `BatteryHub` folder to `Documents\Rainmeter\Skins\`.
2. Rainmeter → **Refresh all**, then load `BatteryHub\BatteryHub.ini`.
3. If you use another port or set a token, edit `Port` and `Token` under
   `[Variables]`. Rainmeter is not a browser, so it works without a token
   when none is set.

## Stream Deck (`streamdeck/com.axthrowa.batteryhub.sdPlugin`)

A **Battery level** action: the key shows one device's level (⚡ while it
charges, `!` when it is low) or the lowest of all. Pressing it refreshes.

1. Make a token in Battery Hub's Local API settings and copy it. The plugin
   runs as a page inside Stream Deck, which the API treats as a browser, so it
   needs the token.
2. Install: copy the `.sdPlugin` folder to
   `%APPDATA%\Elgato\StreamDeck\Plugins\` and restart Stream Deck, or pack it
   into a `.streamDeckPlugin` file with Elgato's `streamdeck pack` and open
   that.
3. Drag **Battery Hub → Battery level** onto a key, paste the token, and pick
   a device. If a key keeps showing "—" while the device is connected, pick the
   device again.

The plugin uses no packages and needs no build step.
