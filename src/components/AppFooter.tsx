// Copyright (c) 2026 AxthrowA. All rights reserved.
import { useState } from "react";
import { useTranslation } from "react-i18next";
import packageInfo from "../../package.json";
import { closeToTray, isTauri } from "../lib/bridge";
import { useUpdates } from "../hooks/useUpdates";

function RefreshIcon({ active }: { active: boolean }) {
  return (
    <svg className={active ? "refresh-icon is-spinning" : "refresh-icon"} width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <path d="M20 11a8 8 0 1 0-2.2 6.8" />
      <path d="M20 4v7h-7" />
    </svg>
  );
}

/** The version in the footer: a click checks for an update, and what the
 *  check found (or the download under way) is shown right beside it. */
function VersionCheck() {
  const { t } = useTranslation();
  const { status, phase, percent, error, busy, check, install } = useUpdates();
  const [asked, setAsked] = useState(false);
  const available = status?.available ?? null;
  const note =
    phase === "checking"
      ? t("updateChecking")
      : phase === "downloading"
        ? t("updateDownloading", { percent: percent ?? 0 })
        : phase === "installing"
          ? t("updateInstalling")
          : error && asked
            ? t("updateCheckFailedShort")
            : available
              ? null
              : asked && status?.lastCheckMs
                ? t("updateUpToDateShort")
                : null;
  return (
    <>
      <button
        type="button"
        className="app-version version-check"
        disabled={busy || !isTauri}
        title={t("versionCheckTitle")}
        onClick={() => {
          setAsked(true);
          void check();
        }}
      >
        v{packageInfo.version}
      </button>
      {note ? (
        <span className="version-note" role="status" title={error ?? undefined}>
          {note}
        </span>
      ) : null}
      {available && !busy ? (
        <button type="button" className="version-update" onClick={() => void install()}>
          {t("updateToVersion", { version: available.version })}
        </button>
      ) : null}
    </>
  );
}

export function AppFooter({
  refreshing,
  ready,
  onRefresh,
  onAddDevice,
}: {
  refreshing: boolean;
  ready: boolean;
  onRefresh: () => void;
  onAddDevice: () => void;
}) {
  const { t } = useTranslation();
  return (
    <footer className="app-bottom">
      <div className="action-row">
        <button
          type="button"
          onClick={onRefresh}
          disabled={refreshing || !ready}
          className="refresh-button"
        >
          <RefreshIcon active={refreshing} />
          {refreshing ? t("refreshing") : t("refreshNow")}
        </button>
        <button type="button" onClick={onAddDevice} className="add-button">
          <span aria-hidden="true">＋</span>
          {t("addDevice")}
        </button>
      </div>

      <div className="app-footnote">
        <span className="app-credit">Created by AxthrowA</span>
        <span className="footnote-divider" aria-hidden="true">·</span>
        <VersionCheck />
        <span className="footnote-divider" aria-hidden="true">·</span>
        <span>
          {t("minimizeHint")}
          {isTauri ? (
            <>
              {" "}
              <button
                type="button"
                onClick={() => void closeToTray()}
                className="close-link"
              >
                {t("close")}
              </button>
            </>
          ) : null}
        </span>
      </div>
    </footer>
  );
}
