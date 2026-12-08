# Device-report relay

**Settings → General → Send device report** posts the report here, and this
Cloudflare Worker forwards it to the developer's Discord channel. The Discord
webhook lives only in the Worker's secrets. Anything compiled into
`battery-hub.exe` can be read by whoever has the file, so the binary now holds
nothing but this relay's address.

What the Worker enforces before Discord is asked anything:

| Check | Limit |
|-------|-------|
| Path / method | `POST /report` only |
| Content type | `application/json` |
| Client | `User-Agent: BatteryHub/<version>`, and `X-Battery-Hub-Version` equal to the report's `appVersion` |
| Size | 1 MB, measured on the body itself rather than trusted from `Content-Length` |
| Shape | `kind: "battery-hub-device-report"`, `format: 1`, semver version, at most 64 devices and 512 HID entries |
| Rate | 1 report per IP per minute, 10 per minute in total |
| Message | Built by the Worker from the report; markdown and `@` stripped from names, `allowed_mentions` off |

The app also waits five minutes between its own sends.

It also accepts a second kind, `battery-hub-learned-device`, for the
community catalogue. It holds one device: name, hex IDs, interface, usage,
report ID, byte offset and maximum. Every field has a fixed shape, and any
other field gets the request refused.

These checks are a filter, not authentication. Nothing a public binary carries
can prove that a request came from it. They keep the channel from being flooded
and keep the message from being anything other than a device list.

A learned device is forwarded with a `sender` tag: the first 6 bytes of
HMAC-SHA256(`SENDER_SALT`, client IP). The same address always gives the same
tag, and without the salt the tag cannot be matched back to an address. A
client that sends its own `sender` is refused. `scripts/build_locations.py`
counts distinct tags, so changing the salt makes every earlier sender look new:
set it once. Without `SENDER_SALT` no tag is added and the script skips those
records.

## Deploy

```bash
cd scripts/report-relay
npx wrangler login
npx wrangler secret put DISCORD_WEBHOOK     # paste the webhook URL
npx wrangler secret put SENDER_SALT         # any long random text; keep it
npx wrangler deploy                          # prints https://battery-hub-report-relay.<you>.workers.dev
```

Then give the build the relay address, followed by `/report`, in either of two
ways:

- in `src-tauri/report-relay.url` (git-ignored), for local builds, or
- through the `BATTERY_HUB_REPORT_RELAY` environment variable. The release
  workflow reads it from the `REPORT_RELAY_URL` repository secret.

A build without either one still saves the report to the desktop. It simply
does not offer to send it.

## Moving off the old webhook

Versions up to 0.3.31 carried the Discord webhook inside the executable. Treat
that URL as public: once the relay is deployed, delete the webhook in Discord
(Channel settings → Integrations → Webhooks), create a new one, and store the
new URL only with `wrangler secret put`.

## Test

```bash
node --test scripts/report-relay/worker.test.mjs
```
