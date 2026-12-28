# Battery Hub release verification

Maintainer: AxthrowA. A published source revision must be attested by an
SSH-signed Git tag; Windows setup and portable executables are signed
separately with Authenticode.
The public Git signing key is in [`signing/allowed_signers`](signing/allowed_signers).
Private signing material must never be committed or copied into a release.

## Checks before distributing

1. `npm ci` and `npm audit` must complete without known vulnerabilities in
   what ships.
   CI runs `npm audit --omit=dev --audit-level=high` (build tools are
   reported but do not block), `cargo deny check` (with
   `src-tauri/deny.toml`) and `cargo audit` on every pull request and on the
   release tag, and `.github/workflows/audit.yml` repeats the audits weekly.
   Dependabot opens update PRs for Cargo, npm and the pinned Action SHAs.
2. `npm run build`, `cargo test --manifest-path src-tauri/Cargo.toml`, and
   `cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings`
   must pass.
3. `git -c gpg.ssh.allowedSignersFile=signing/allowed_signers tag -v v0.3.5`
   must verify the release source. The tag must point to the tested commit.
4. Check `Get-AuthenticodeSignature` on both the setup executable and portable
   executable, inspect their signer and version, and compare the portable ZIP's
   embedded executable hash with the signed executable.

## Publishing a release (updater)

Installed copies look for `latest.json` on the newest *published* release of
the public [`Axthrowa/battery-hub-releases`](https://github.com/Axthrowa/battery-hub-releases)
repository. This source repository is private, and a private repository's
release files cannot be downloaded by anyone without access to it. The release
workflow therefore publishes there, as a draft: nothing reaches users until
the draft is published. Versions up to 0.3.39 point at this repository's own
releases and cannot find updates; they have to be replaced by hand once.

One-time setup:

1. Generate the updater key on your own machine and choose its password:

   ```powershell
   npx tauri signer generate -w "$env:USERPROFILE\.tauri\battery-hub.key"
   ```

   Put the contents of the `.key.pub` file into `plugins.updater.pubkey` in
   `src-tauri/tauri.conf.json`. Back up the private key: without it, no
   installed copy will ever accept another update.
2. Create the public `Axthrowa/battery-hub-releases` repository with a README
   (the release tags need a commit to point at), and a fine-grained personal
   access token limited to that repository with **Contents: Read and write**.
3. Create a GitHub **environment** named `release` (Settings → Environments)
   with yourself as a required reviewer and the deployment branch rule
   limited to tags `v*`. Add these as *environment* secrets, not repository
   secrets, so a workflow can only read them after you approve the run:
   `TAURI_SIGNING_PRIVATE_KEY` (the private key
   file's contents), `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`, `REPORT_RELAY_URL`
   (the relay address ending in `/report`, see
   `scripts/report-relay/README.md`) and `RELEASES_TOKEN` (the token above).
   When the token expires, the release step fails until a new one is stored.
4. Set up the catalog key (below).

### Catalog key

The device-location catalog and the battery-query rules have a signing key of
their own. While `src-tauri/keys/catalog.pub` says `UNSET`, the app reads
neither file and the release leaves out their `.catalog.sig` files with a
warning. To switch it on:

1. Generate the key on your own machine and choose its password:

   ```powershell
   npx tauri signer generate -w "$env:USERPROFILE\.tauri\battery-hub-catalog.key"
   ```

   Do not reuse the updater key; a test refuses it.
2. Add the environment secrets `CATALOG_SIGNING_PRIVATE_KEY` (the private key
   file's contents) and `CATALOG_SIGNING_PRIVATE_KEY_PASSWORD` to `release`.
3. Replace the line in `src-tauri/keys/catalog.pub` with the contents of the
   `.key.pub` file, commit, and release. A key in that file without the secret,
   or with one that does not belong to it, fails the release.

Back up the private key: installed copies accept these files from no other, so
a new key reaches them only with an app update.

### Release token

`RELEASES_TOKEN` can rewrite the manifest and the files in
`battery-hub-releases`. The updater signature stops it from shipping a new
malicious installer, and `requireSignedVersion` stops it from re-serving an
old signed one under a newer version number (CVE-2026-95625). Keep it short
anyway:

- Fine-grained, that one repository only, **Contents: Read and write**, no
  other permission.
- Expiry at most 90 days. Rotate it before it runs out and write the date
  here: *last rotated: — (fill in) · next rotation due: —*.
- After a suspected leak: revoke it on GitHub at once, check the latest
  release and `latest.json` in `battery-hub-releases` against the
  `SHA256SUMS-*.txt` of the workflow run, then create a new one.

Each release:

1. Raise the version with `npm run version:set -- 0.3.44`. It writes
   `package.json`, `package-lock.json`, `src-tauri/tauri.conf.json`,
   `src-tauri/Cargo.toml` and `src-tauri/Cargo.lock` together. Merge it
   only once CI is green: `gh pr merge <n> --merge --auto` waits for the
   checks (with `main` protected to require them). A PR merged before CI
   finished let clippy errors and a missing Docker file reach a release tag
   twice in 0.5.7.
   Write what changed in `src/release-notes.md`, under `# <version>`, in
   English and Turkish, one line per item. It is the body of the release and
   what the app shows after the update; the workflow refuses a tag whose
   version it does not name.
2. Tag the merged commit on `main` and push the tag:
   `git tag -s v0.3.44 -m v0.3.44 && git push origin v0.3.44`.
   The workflow refuses a tag that does not match all of those files.
   **A version that is only built locally is never offered as an update.**
   Installed copies only see what is published in `battery-hub-releases`.
3. `.github/workflows/release.yml` first runs the whole of `ci.yml` (tests,
   clippy, Vitest, relay and Python tests, cargo deny, cargo audit, npm audit),
   then waits for your approval of the `release` environment. It builds the
   NSIS installer for x64 and ARM64 with `src-tauri/tauri.release.conf.json`,
   which turns on `createUpdaterArtifacts`. It uploads the installers, their
   `.sig`, `latest.json`, the portable exes, `SHA256SUMS-<arch>.txt` and a
   CycloneDX SBOM per architecture to a draft release in
   `battery-hub-releases`, and records build provenance (below).
4. Check the draft, then publish it. Publishing runs `manifest.yml` in
   `battery-hub-releases`, which copies the release's `latest.json` into that
   repository's `main` branch.

From 0.3.46, installed copies read the manifest from the GitHub contents API
(`api.github.com/.../contents/latest.json`), falling back to the release
download. Release downloads redirect to `release-assets.githubusercontent.com`,
and some networks stall about 20 s on its TLS handshake. A check through it
was slow and an install often failed on the first try. The installer can only
come from there, so it is retried.

The updater signature covers the exact installer bytes. Authenticode-signing
the installer after the workflow has built it would invalidate the `.sig`, so
Authenticode signing for updater builds belongs inside the build, through
`bundle.windows.signCommand` or a certificate thumbprint. Local
`npm run tauri:build` does not create updater artifacts and needs no updater
key.

### Signed version (CVE-2026-95625)

`plugins.updater.requireSignedVersion` is on (since 0.3.52). The updater then
accepts an installer only when the version inside its signature matches the
version `latest.json` announces. `tauri build` from `@tauri-apps/cli` 2.12.1
writes that version automatically; a `.sig` made by an older CLI, or by
`tauri signer sign` without `--app-version`, is rejected. Before the first
release with this switch, make one test tag and check that an installed
0.3.51 still updates to it (0.3.51 does not check yet; the build after it
does). The unit test `the_signed_version_is_required_and_the_webview_cannot_install`
keeps the switch on.

To see the protection work: serve a `latest.json` that names version 9.9.9
with the URL and `.sig` of an older release (for example with a local HTTPS
proxy, or a fork of the releases repository and a build that points
`MANIFEST_API` at it). The update must fail with *"The update was signed for version … but the
update endpoint announced version 9.9.9"*.

### Build provenance

Each release file gets a signed SLSA provenance attestation from
`actions/attest-build-provenance`. Check a download with
`gh attestation verify <file> --repo Axthrowa/battery-hub`.
GitHub stores attestations for *private* repositories only on Enterprise
Cloud plans, and verifying needs read access to the source repository, so on a
personal plan this step is allowed to fail and the `SHA256SUMS-<arch>.txt`
files are what users can check. Try it on the first tagged release; if it
fails, the options are making the source repository public or moving the
release workflow into the public `battery-hub-releases` repository.

### Code signing in CI

Since June 2023 every publicly trusted code-signing key (OV and EV) lives on a
hardware token or a cloud HSM, so a `.pfx` file in a secret is no longer an
option. With a cloud HSM (DigiCert KeyLocker, SSL.com eSigner, Certum
SimplySign, Azure Artifact Signing, …) put the provider's sign command into the
environment secret `WINDOWS_SIGN_COMMAND`, with `%1` where the file goes; the
workflow turns it into `bundle.windows.signCommand`, so Tauri signs the app
exe and the installer *before* the updater signature is made. Its login goes
into `SIGN_USER` / `SIGN_SECRET`, which the command reads from the
environment. Example for signtool with a cloud KSP:
`signtool sign /fd sha256 /tr http://timestamp.digicert.com /td sha256 /csp "<KSP name>" /kc "<key id>" /f cert.crt %1`.
Without the secret, the release is built unsigned as before.

### winget

`packaging/winget/manifests/a/AxthrowA/BatteryHub/<version>/` holds the three
manifests. After a release is published (not while it is a draft):

1. `winget install Microsoft.WingetCreate`
2. `wingetcreate update AxthrowA.BatteryHub --version 0.4.1 --urls <x64 setup URL> <arm64 setup URL> --submit`
   downloads both installers, fills in the SHA-256 and opens the pull request
   to `microsoft/winget-pkgs`. The first time, submit the folder above with
   `wingetcreate submit packaging/winget/manifests/a/AxthrowA/BatteryHub/0.4.0`
   after running `wingetcreate update … --out packaging/winget` to fill the hashes.
3. Copy the updated manifests back into `packaging/winget/`.

The winget validation pipeline runs the installer in a clean VM; an unsigned
or self-signed installer passes, but SmartScreen will still warn users who
download it by hand until the installer carries a trusted signature.

Name: winget already has `DORON177.BatteryHub`, a different app with the same
name and purpose. The identifier `AxthrowA.BatteryHub` does not clash, but
`winget search "battery hub"` shows both. Decide whether to keep the name
(and say "by AxthrowA" in `ShortDescription`) or rename before a wide release.

### ARM64

Releases build for `aarch64-pc-windows-msvc` as well. `hidapi`, WebView2 and
the Windows APIs used are available on ARM64, but the vendor readers (Razer,
Logitech HID++, Ajazz, Soundcore, …) have only been tested on x64 hardware.
Mark the ARM64 files as such in the release notes until someone has run them
on a Windows on ARM laptop with real devices.

## Code-signing certificate

The current `CN=Axthrowa` Windows code-signing certificate is self-signed. It
provides local integrity checking but is **not a trusted public-distribution
identity** on other PCs. Before a broad public launch, use a certificate from a
trusted code-signing provider or Microsoft Store distribution, then rebuild and
verify every artifact. Do not instruct users to disable SmartScreen or install
an unknown root certificate merely to run the app.

Known advisory exceptions from the 2026-09-24 lockfile scan: `glib 0.18.5`
(`RUSTSEC-2024-0429`) is Linux-only and absent from the Windows target graph;
`proc-macro-error` is Linux-only in this graph. The `unic-*` advisories are
unmaintained-package notices pulled through Tauri's `urlpattern`, not reported
exploitable vulnerabilities. Re-check the advisory database for each release.

# Building, signing and Smart App Control

These sections used to be in the README. They are for whoever builds and signs
Battery Hub, not for someone installing it.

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
scripts\sign-portable.ps1 -ExePath ".\Battery Hub_<version>_x64-setup.exe"
```

Sign the installer as well as the executable inside it — SAC judges each file on
its own, and that cuts both ways: a signed installer of its own can be allowed
while the application it lays down is still refused. That is why the install
step keeps the previous `battery-hub.exe` as `onceki-battery-hub.exe`; without
it, installing a build SAC will not run leaves the machine with no working copy.

`scripts/install/` does the same job in plain PowerShell, for the times a fresh
installer is still waiting on its verdict. Copy the signed `battery-hub.exe`,
`WebView2Loader.dll` and the four files from that directory into one folder and
run `Kur.cmd`. It installs to `%LOCALAPPDATA%\Programs\Battery Hub` (from
0.4.0; data stays in `%LOCALAPPDATA%\Battery Hub`), creates the Start
Menu entry and the Add/Remove Programs entry, and drops `Kaldir.cmd` next to
the binary for uninstalling. Neither script touches `devices.json` or the
settings store, except that uninstalling asks whether to delete them too.

Both `.cmd` files stop with a message unless the signature is `Valid`:
`Kur.cmd` checks `install.ps1`, `uninstall.ps1`, `battery-hub.exe` and
`WebView2Loader.dll` (all before the running app is stopped; the exe, the dll
and `uninstall.ps1` are checked again as the copies that get installed),
`Kaldir.cmd` checks `uninstall.ps1`. So the package needs `install.ps1` and
`uninstall.ps1` signed too (`scripts\sign-portable.ps1 -ExePath` takes any file), and the signing
certificate has to be trusted on the PC where it runs: the self-signed
`CN=Axthrowa` certificate reports `UnknownError`/`NotTrusted` anywhere it has
not been imported, and users get the stop message. A user who built the files
themselves runs `Kur.cmd /yerel` (or `Kaldir.cmd /yerel`), which skips the
checks; a downloaded package is downloaded again from the release page
instead. `Kaldir.cmd` itself cannot carry a signature (a `.cmd` has none).
`battery-hub.exe` and `uninstall.ps1` must be signed with the same certificate
as `install.ps1`, and `WebView2Loader.dll` by Microsoft Corporation; a valid
signature of anyone else is refused. When the certificate is not yet known to
the PC, PowerShell asks whether to run the script (the default is no; "run once" asks again on the next run);
`Kur.cmd` says so before the call. A failed install leaves the previous
installation as it was and starts the app again if it was running; if a file
cannot be put back, the script names it and leaves the app closed. After
`Kur.cmd /yerel`, the Add/Remove Programs entry calls `Kaldir.cmd /yerel`.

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

## Device-location catalog

Once the [catalog key](#catalog-key) is set up, `catalog/device-locations.json`
is signed with it and attached to every release as `device-locations.json` +
`.catalog.sig` (release workflow, x64 job); until then the app does not read
the file. The release also carries a `.sig` by the updater key, for older app
versions.
To publish new entries, save the `battery-hub-learned-device-*.json` files from
the Discord channel into one folder and run

```bash
python scripts/build_locations.py path/to/shared            # review only
python scripts/build_locations.py path/to/shared --write    # add and raise version
```

An entry is proposed only when at least 3 different senders shared the same
location and 3 in 4 of the senders for that device agree; a sender is a
network, not a person (`scripts/report-relay/README.md`). The catalog holds
vendor usage pages only (`0xFF00` and up), and a device already in it is never
changed. Read the printed review, check the
diff, and release. The app refuses a file older than the one shipped with it or the last
one it read, and any field it does not know.

## Battery-query rules

`catalog/device-queries.json` holds battery queries for models no reader
covers yet, as data (`src-tauri/src/devices/rules.rs`). Once the catalog key is
set up, it is signed and published beside the catalog (`device-queries.json` +
`.catalog.sig`), checked by the app once a day, and follows the same trust
rules: catalog key, no unknown fields, no older file. Add a rule, raise
`version` by one, and release:

```json
{
  "name": "X9", "brand": "MCHOSE", "kind": "headset",
  "vendorId": 4660, "productIds": [22136], "interface": 3,
  "request": { "report": "output", "bytes": [85, 101, 1], "padTo": 64 },
  "reply": {
    "report": "input", "length": 64, "attempts": 8,
    "pattern": [85, 101, null, 2],
    "level": { "at": 2, "min": 0, "max": 100 },
    "charging": { "at": 4, "mask": 1 },
    "offline": { "at": 2, "value": 255 }
  }
}
```

- `interface` or `usagePage`: a rule must name its target. Without an `interface` (a negative number counts as none), `usagePage` must be a vendor page, 0xFF00 or above; otherwise the rule is refused, because its bytes would reach every collection of the device, the standard mouse and keyboard ones included.
- `request.report`: `output` or `feature`; byte 0 is the report ID; 64 bytes at most.
- `reply.report`: `input` (read up to `attempts` reports, 1–16) or `feature` (read back `featureId`).
- `pattern`: the reply's first bytes, `null` for any; at least one byte pinned.
- `level`: the byte and its raw range, scaled to percent; a raw value above `max` is no reading.
- `charging` (byte & mask) and `offline` (byte == value) are optional.

A rule is used only for hardware that is plugged in and that no dedicated
reader covers (Razer, Logitech, SteelSeries, Ajazz, Aula ids are skipped).
Only put battery *queries* here: the file can send any bytes to the named
device, which is why only a signed file is read. Before adding a rule, check
it on the hardware with `scripts/hid-probe.py`.
