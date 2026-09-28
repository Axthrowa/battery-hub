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
