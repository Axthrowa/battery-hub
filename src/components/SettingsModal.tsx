// Copyright (c) 2026 AxthrowA. All rights reserved.
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { useDialog } from "../hooks/useDialog";

import { AppearanceTab } from "./settings/AppearanceTab";
import { GamesTab } from "./settings/GamesTab";
import { GeneralTab } from "./settings/GeneralTab";
import { ImagesTab } from "./settings/ImagesTab";
import { NotificationsTab } from "./settings/NotificationsTab";

export interface SettingsModalProps {
  open: boolean;
  onClose: () => void;
  /** Pick a picture and place it in the named frame — see `ImageCropModal`. */
  requestImage: (which: "background" | "devices") => Promise<string | null>;
}

type SettingsTab = "appearance" | "general" | "notifications" | "games" | "images";

const SETTINGS_TABS = [
  { id: "appearance", labelKey: "tabAppearance" },
  { id: "general", labelKey: "tabGeneral" },
  { id: "notifications", labelKey: "tabAlerts" },
  { id: "games", labelKey: "tabGames" },
  { id: "images", labelKey: "tabImages" },
] as const satisfies ReadonlyArray<{
  id: SettingsTab;
  labelKey: "tabAppearance" | "tabGeneral" | "tabAlerts" | "tabGames" | "tabImages";
}>;

export function SettingsModal({ open, onClose, requestImage }: SettingsModalProps) {
  const { t } = useTranslation();
  const [activeTab, setActiveTab] = useState<SettingsTab>("appearance");
  const panel = useDialog<HTMLDivElement>(open, onClose);
  if (!open) return null;

  return (
    <div
      className="fixed inset-0 z-50 flex items-end justify-center bg-black/60 backdrop-blur-sm sm:items-center"
      onClick={onClose}
    >
      <div
        ref={panel}
        className="settings-panel"
        role="dialog"
        aria-modal="true"
        aria-labelledby="settings-title"
        tabIndex={-1}
        onClick={(event) => event.stopPropagation()}
      >
        <div className="settings-header">
          <div>
            <p className="section-kicker">BATTERY HUB</p>
            <h2 id="settings-title">{t("settings")}</h2>
          </div>
          <button
            type="button"
            autoFocus
            onClick={onClose}
            className="icon-button"
            aria-label={t("close")}
          >
            ✕
          </button>
        </div>

        <div
          className="settings-nav"
          role="tablist"
          aria-label={t("settingsSections")}
          onKeyDown={(event) => {
            // Arrow keys walk the tabs, Home and End jump to the ends.
            const at = SETTINGS_TABS.findIndex((item) => item.id === activeTab);
            const to =
              event.key === "ArrowRight" || event.key === "ArrowDown"
                ? (at + 1) % SETTINGS_TABS.length
                : event.key === "ArrowLeft" || event.key === "ArrowUp"
                  ? (at - 1 + SETTINGS_TABS.length) % SETTINGS_TABS.length
                  : event.key === "Home"
                    ? 0
                    : event.key === "End"
                      ? SETTINGS_TABS.length - 1
                      : -1;
            if (to === -1) return;
            event.preventDefault();
            setActiveTab(SETTINGS_TABS[to].id);
            document.getElementById(`settings-tab-${SETTINGS_TABS[to].id}`)?.focus();
          }}
        >
          {SETTINGS_TABS.map((item) => (
            <button
              key={item.id}
              id={`settings-tab-${item.id}`}
              type="button"
              role="tab"
              className={`settings-tab${activeTab === item.id ? " is-active" : ""}`}
              aria-selected={activeTab === item.id}
              aria-controls="settings-tabpanel"
              tabIndex={activeTab === item.id ? 0 : -1}
              onClick={() => setActiveTab(item.id)}
            >
              {t(item.labelKey)}
            </button>
          ))}
        </div>

        <div
          className="settings-content"
          key={activeTab}
          id="settings-tabpanel"
          role="tabpanel"
          aria-labelledby={`settings-tab-${activeTab}`}
        >
          {activeTab === "appearance" ? <AppearanceTab /> : null}
          {activeTab === "general" ? <GeneralTab /> : null}
          {activeTab === "notifications" ? <NotificationsTab /> : null}
          {activeTab === "games" ? <GamesTab /> : null}
          {activeTab === "images" ? <ImagesTab requestImage={requestImage} /> : null}
        </div>

        <div className="settings-footer">
          <button
            type="button"
            onClick={onClose}
            className="refresh-button"
          >
            {t("done")}
          </button>
        </div>
      </div>
    </div>
  );
}
