// Copyright (c) 2026 AxthrowA. All rights reserved.
import { useTranslation } from "react-i18next";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useSettings } from "../context/SettingsContext";
import { isTauri } from "../lib/bridge";
import { NOTES_VERSION, OWN_NOTES, noteLines } from "../lib/releaseNotes";

/** The window that opens once after an update (`update_card.rs`): what the new
 *  version brought. The address carries the version it replaced, if known. */
export function UpdatedCard() {
  const { t } = useTranslation();
  const { settings } = useSettings();
  const previous = window.location.hash.split("=")[1];
  const close = () => {
    if (isTauri) void getCurrentWindow().close();
  };

  return (
    <div className="update-card" role="dialog" aria-labelledby="updated-card-title">
      <header className="update-card-head" data-tauri-drag-region>
        <div data-tauri-drag-region>
          <p className="update-card-kicker" data-tauri-drag-region>
            Battery Hub
          </p>
          <h1 id="updated-card-title" className="update-card-title" data-tauri-drag-region>
            {t("updatedTitle", { version: NOTES_VERSION })}
          </h1>
          {previous ? (
            <p className="update-card-current" data-tauri-drag-region>
              {t("updatedFrom", { version: previous })}
            </p>
          ) : null}
        </div>
        <button type="button" className="update-card-close" onClick={close} aria-label={t("close")}>
          ✕
        </button>
      </header>
      <section className="update-card-notes" aria-label={t("updateCardNotes")}>
        <h2>{t("updateCardNotes")}</h2>
        <ul>
          {noteLines(OWN_NOTES, settings.locale).map((line) => (
            <li key={line}>{line}</li>
          ))}
        </ul>
      </section>
      <footer className="update-card-actions">
        <button type="button" className="update-card-install" onClick={close}>
          {t("close")}
        </button>
      </footer>
    </div>
  );
}
