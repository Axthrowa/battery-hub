# Security policy

## Reporting a vulnerability

Please report security problems privately, not in a public issue:

- GitHub: **Security → Report a vulnerability** on
  [`Axthrowa/battery-hub-releases`](https://github.com/Axthrowa/battery-hub-releases/security/advisories/new)
  (private vulnerability reporting must be enabled in that repository's
  settings).

Include the Battery Hub version (Settings → General), what you did, and what
happened. You will get an answer within 7 days. Please give a fix 90 days
before publishing details.

## Supported versions

Only the newest published release gets security fixes. Installed copies offer
the update and install it when you agree (Settings → General → Updates); a
portable copy has to be replaced by hand.

| Version | Supported |
| --- | --- |
| Latest release | Yes |
| Older releases | No — update first |

## What is in scope

- The tray process and dashboard (`src-tauri/`, `src/`), including the local
  API on `127.0.0.1`, the updater, and how secrets are stored.
- The report relay (`scripts/report-relay/`).
- The release pipeline (`.github/workflows/`).

How releases are signed and how to verify a download is described in
[`RELEASE.md`](RELEASE.md).
