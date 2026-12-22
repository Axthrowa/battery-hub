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
| Fields | Only the fields the app writes, each with its type; one of another type gets the report refused, and the answer names it. Unknown fields are dropped, long texts and the other lists are cut |
| Rate | 1 request per sender per minute, 10 per minute for everyone, both counted per Cloudflare location. If either limiter binding is missing, every report gets a 503 |
| Message | Built by the Worker from the report; markdown, `@` and invisible characters stripped from names, links and invites in them broken with a space, `allowed_mentions` and previews off |

The app also waits five minutes between its own reports, and one minute between
shared devices.

A sender is a network, not a single address: the first three numbers of an
IPv4 address (`/24`), or the first four groups of an IPv6 address (`/64`).
People in one such network share the limit of one request per minute; the app
asks them to try again in a few minutes.

What is forwarded is a new file made of the checked fields. Reports of older
app versions and of newer ones both pass: a field that is missing or `null` is
fine. Two fields are left out because adding a device does not need them:
`drainByGame` (battery use per game) and `historyKey`. When the app gets a new
report field that should reach the channel, add it to `SEEN` or
`DEVICE_REPORT` in `worker.js` and deploy the relay before the app release.

It also accepts a second kind, `battery-hub-learned-device`, for the
community catalogue. It holds one device: name, hex IDs, interface, usage,
report ID, byte offset and maximum. Every field has a fixed shape and the
range the app accepts (name 1-120 characters, byte offset 0-15, maximum 0-100, interface -1 to 64),
and any other field gets the request refused.

These checks are a filter, not authentication. Nothing a public binary carries
can prove that a request came from it. They keep the channel from being flooded
and keep the message from being anything other than a device list.

A learned device is forwarded with a `sender` tag: the first 6 bytes of
HMAC-SHA256(`SENDER_SALT`, sender network). The same network always gives the
same tag, and without the salt the tag cannot be matched back to a network. A
client that sends its own `sender` is refused. `scripts/build_locations.py`
counts distinct tags, so changing the salt makes every earlier sender look new:
set it once. Without `SENDER_SALT` no tag is added and the script skips those
records.

Tags can only be compared when they were made the same way. After a change to
`senderKey` or to the salt, keep the records from before that deploy in another
folder and do not give both folders to the script in one run.

## Deploy

```bash
cd scripts/report-relay
npx wrangler login
npx wrangler secret put DISCORD_WEBHOOK     # paste the webhook URL
npx wrangler secret put SENDER_SALT         # any long random text; keep it
npx wrangler deploy                          # prints https://battery-hub-report-relay.<you>.workers.dev
```

For a relay that is already running, start with `npx wrangler secret list`. Set
only a secret that is missing, before the deploy; a `SENDER_SALT` that is
listed stays as it is.

The limiters in `wrangler.toml` need Wrangler 4.36 or later. Check that the
deploy output lists both `REPORT_LIMITER` and `GLOBAL_LIMITER`: without them
the relay answers 503 and the app shows "The relay is unavailable (503)."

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
