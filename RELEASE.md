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

Installed copies look for `latest.json` on the newest *published* GitHub
release, so the release workflow creates a draft and nothing reaches users
until the draft is published.

One-time setup:

1. Generate the updater key on your own machine and choose its password:
   `npx tauri signer generate -w %USERPROFILE%\.tauri\battery-hub.key`.
   Put the contents of the `.key.pub` file into `plugins.updater.pubkey` in
   `src-tauri/tauri.conf.json`. Back up the private key: without it, no
   installed copy will ever accept another update.
2. Add these repository secrets: `TAURI_SIGNING_PRIVATE_KEY` (the private key
   file's contents), `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`, and
   `REPORT_RELAY_URL` (the relay address ending in `/report`, see
   `scripts/report-relay/README.md`).

Each release:

1. Raise the version in `package.json`, `src-tauri/Cargo.toml` and
   `src-tauri/tauri.conf.json`, then merge.
2. Tag and push the tag: `git tag -s v0.3.32 -m v0.3.32 && git push origin v0.3.32`.
   The workflow refuses a tag that does not match `package.json`.
3. `.github/workflows/release.yml` runs the tests and builds the NSIS installer
   with `src-tauri/tauri.release.conf.json`, which turns on
   `createUpdaterArtifacts`. It uploads the installer, its `.sig` and
   `latest.json` to a draft release.
4. Check the draft, then publish it.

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
