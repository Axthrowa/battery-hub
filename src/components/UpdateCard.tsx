// Copyright (c) 2026 AxthrowA. All rights reserved.
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { isTauri } from "../lib/bridge";
import { useUpdates } from "../hooks/useUpdates";
import { useSettings } from "../context/SettingsContext";
import { noteLines } from "../lib/releaseNotes";

/**
 * The window that opens in the corner of the screen when a check at launch
 * finds a new version (`update_card.rs`): what changed, and one button. It
 * closes once the download runs, and opens again if the update fails.
 */
export function UpdateCard() {
  const { t } = useTranslation();
  const { settings } = useSettings();
  const [asked, setAsked] = useState(false);
  const { status, phase, percent, error, busy, install } = useUpdates();
  const available = status?.available ?? null;
  const close = () => {
    if (isTauri) void getCurrentWindow().close();
  };
  // Not on the click: the request must have reached the tray process first.
  useEffect(() => {
    if (asked && phase === "downloading") close();
  }, [asked, phase]);
  const lines = noteLines(available?.notes, settings.locale);
  const problem = error ?? status?.error;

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
      {problem ? (
        <p className="update-card-error" role="alert">
          {problem}
        </p>
      ) : null}

      <footer className="update-card-actions">
        <button type="button" className="update-card-later" onClick={close}>
          {t("updateCardLater")}
        </button>
        <button type="button" className="update-card-install" disabled={busy || !available} onClick={() => {
            setAsked(true);
            void install();
          }}>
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
