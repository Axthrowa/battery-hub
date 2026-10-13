# Battery Hub release verification

Maintainer: AxthrowA. A published source revision must be attested by an
SSH-signed Git tag; Windows setup and portable executables are signed
separately with Authenticode.
The public Git signing key is in [`signing/allowed_signers`](signing/allowed_signers).
Private signing material must never be committed or copied into a release.

## Checks before distributing

1. `npm ci` and `npm audit` must complete without known vulnerabilities.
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
   `npx tauri signer generate -w %USERPROFILE%\.tauri\battery-hub.key`.
   Put the contents of the `.key.pub` file into `plugins.updater.pubkey` in
   `src-tauri/tauri.conf.json`. Back up the private key: without it, no
   installed copy will ever accept another update.
2. Create the public `Axthrowa/battery-hub-releases` repository with a README
   (the release tags need a commit to point at), and a fine-grained personal
   access token limited to that repository with **Contents: Read and write**.
3. Add these repository secrets: `TAURI_SIGNING_PRIVATE_KEY` (the private key
   file's contents), `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`, `REPORT_RELAY_URL`
   (the relay address ending in `/report`, see
   `scripts/report-relay/README.md`) and `RELEASES_TOKEN` (the token above).
   When the token expires, the release step fails until a new one is stored.

Each release:

1. Raise the version with `npm run version:set -- 0.3.44`. It writes
   `package.json`, `package-lock.json`, `src-tauri/tauri.conf.json`,
   `src-tauri/Cargo.toml` and `src-tauri/Cargo.lock` together. Merge it.
2. Tag the merged commit on `main` and push the tag:
   `git tag -s v0.3.44 -m v0.3.44 && git push origin v0.3.44`.
   The workflow refuses a tag that does not match all of those files.
   **A version that is only built locally is never offered as an update.**
   Installed copies only see what is published in `battery-hub-releases`.
3. `.github/workflows/release.yml` runs the tests and builds the NSIS installer
   with `src-tauri/tauri.release.conf.json`, which turns on
   `createUpdaterArtifacts`. It uploads the installer, its `.sig`,
   `latest.json` and the portable exe to a draft release in
   `battery-hub-releases`.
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
