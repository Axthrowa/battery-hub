// Copyright (c) 2026 AxthrowA. All rights reserved.
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useTranslation } from "react-i18next";
import { isTauri } from "../lib/bridge";
import appIcon from "../../src-tauri/icons/128x128.png";

function GaugeIcon() {
  return (
    <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" aria-hidden="true">
      <path d="M4.5 17a8.5 8.5 0 1 1 15 0" />
      <path d="m12 13 4-4.5" />
      <circle cx="12" cy="13" r="1.4" fill="currentColor" stroke="none" />
    </svg>
  );
}

function AssistantIcon() {
  return (
    <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <path d="M12 3v2m0 14v2M4.9 4.9l1.4 1.4m11.4 11.4 1.4 1.4M3 12h2m14 0h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4" />
      <circle cx="12" cy="12" r="4" />
    </svg>
  );
}

function GearIcon() {
  return (
    <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8">
      <circle cx="12" cy="12" r="3.2" />
      <path
        strokeLinecap="round"
        d="M19.4 15a1.7 1.7 0 0 0 .3 1.9l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.9-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.9.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.9 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.9l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.9.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.9-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.9V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z"
      />
    </svg>
  );
}

export function AppHeader({
  onOpenAssistant,
  onOpenPolling,
  onOpenSettings,
}: {
  onOpenAssistant: () => void;
  onOpenPolling: () => void;
  onOpenSettings: () => void;
}) {
  const { t } = useTranslation();
  return (
    // The window has no system title bar: the header is what moves it.
    <header className="app-header" data-tauri-drag-region="deep">
      <div className="app-brand">
        <span className="app-mark" aria-hidden="true">
          <img src={appIcon} alt="" width={43} height={43} draggable={false} />
        </span>
        <div className="app-brand-copy">
          <p className="app-eyebrow">{t("brandKicker")}</p>
          <h1 className="app-title">{t("appName")}</h1>
        </div>
      </div>
      <div className="app-header-actions">
        <button
          type="button"
          onClick={onOpenAssistant}
          className="icon-button"
          aria-label={t("assistant")}
          title={t("assistant")}
        >
          <AssistantIcon />
        </button>
        <button
          type="button"
          onClick={onOpenPolling}
          className="icon-button"
          aria-label={t("pollingTest")}
          title={t("pollingTest")}
        >
          <GaugeIcon />
        </button>
        <button
          type="button"
          onClick={onOpenSettings}
          className="icon-button settings-trigger"
          aria-label={t("settings")}
          title={t("settings")}
        >
          <GearIcon />
        </button>
        {isTauri ? (
          <span className="window-controls">
            <button
              type="button"
              onClick={() => void getCurrentWindow().minimize()}
              className="window-button"
              aria-label={t("minimize")}
              title={t("minimize")}
            >
              <svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true">
                <path d="M2 6h8" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" />
              </svg>
            </button>
            <button
              type="button"
              onClick={() => void getCurrentWindow().close()}
              className="window-button is-close"
              aria-label={t("close")}
              title={t("close")}
            >
              <svg width="12" height="12" viewBox="0 0 12 12" aria-hidden="true">
                <path d="m2.5 2.5 7 7m0-7-7 7" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" />
              </svg>
            </button>
          </span>
        ) : null}
      </div>
    </header>
  );
}
