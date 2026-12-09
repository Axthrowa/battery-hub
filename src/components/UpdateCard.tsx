// Copyright (c) 2026 AxthrowA. All rights reserved.
import { useTranslation } from "react-i18next";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { isTauri } from "../lib/bridge";
import { useUpdates } from "../hooks/useUpdates";

/** The release notes without the lines every release repeats. */
function changes(notes: string | null | undefined): string[] {
  return (notes ?? "")
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter((line) => line.startsWith("- "))
    .map((line) => line.slice(2))
    .filter((line) => !/^\d+\.\d+\.\d+$/.test(line))
    .slice(0, 30);
}

/**
 * The window that opens in the corner of the screen when a check at launch
 * finds a new version (`update_card.rs`): what changed, and one button.
 */
export function UpdateCard() {
  const { t } = useTranslation();
  const { status, phase, percent, error, busy, install } = useUpdates();
  const available = status?.available ?? null;
  const close = () => {
    if (isTauri) void getCurrentWindow().close();
  };
  const lines = changes(available?.notes);

  return (
    <div className="update-card" role="dialog" aria-labelledby="update-card-title">
      <header className="update-card-head" data-tauri-drag-region>
        <div data-tauri-drag-region>
          <p className="update-card-kicker" data-tauri-drag-region>
            Battery Hub
          </p>
          <h1 id="update-card-title" className="update-card-title" data-tauri-drag-region>
            {available ? t("updateCardTitle", { version: available.version }) : t("updateCheckNow")}
          </h1>
          {available ? (
            <p className="update-card-current" data-tauri-drag-region>
              {t("updateCardCurrent", { version: available.currentVersion })}
            </p>
          ) : null}
        </div>
        <button type="button" className="update-card-close" onClick={close} aria-label={t("close")}>
          ✕
        </button>
      </header>

      <section className="update-card-notes" aria-label={t("updateCardNotes")}>
        <h2>{t("updateCardNotes")}</h2>
        {lines.length ? (
          <ul>
            {lines.map((line, index) => (
              <li key={index}>{line}</li>
            ))}
          </ul>
        ) : (
          <p>{t("updateCardNoNotes")}</p>
        )}
      </section>

      {phase === "downloading" ? (
        <div className="update-progress" aria-label={t("updateDownloading", { percent: percent ?? 0 })}>
          <span style={{ width: `${percent ?? 4}%` }} />
        </div>
      ) : null}
      {available && status && !status.installable ? <p className="update-card-hint">{t("updatePortableHint")}</p> : null}
      {error ? (
        <p className="update-card-error" role="alert">
          {error}
        </p>
      ) : null}

      <footer className="update-card-actions">
        <button type="button" className="update-card-later" onClick={close}>
          {t("updateCardLater")}
        </button>
        <button type="button" className="update-card-install" disabled={busy || !available} onClick={() => void install()}>
          {phase === "downloading"
            ? t("updateDownloading", { percent: percent ?? 0 })
            : phase === "installing"
              ? t("updateInstalling")
              : status?.installable === false
                ? t("updateDownloadPage")
                : t("updateCardInstall")}
        </button>
      </footer>
    </div>
  );
}
