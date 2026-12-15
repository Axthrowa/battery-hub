// Copyright (c) 2026 AxthrowA. All rights reserved.
import React, { Suspense, lazy } from "react";
import ReactDOM from "react-dom/client";
import { SettingsProvider, applyStoredTheme, storedLocale } from "./context/SettingsContext";
import { loadLanguage } from "./i18n";
import "./styles.css";

applyStoredTheme();

const trayCard = window.location.hash === "#tray";
const updateCard = window.location.hash === "#update";
if (updateCard) document.documentElement.classList.add("is-update");

// Each window loads only its own code: the tray card does not parse the
// whole dashboard, so it opens faster and stays lighter. (The mini HUD is a
// native window: src-tauri/src/hud_window.rs.)
const View = lazy(() =>
  trayCard
    ? import("./components/TrayPopover").then((m) => ({ default: m.TrayPopover }))
    : updateCard
      ? import("./components/UpdateCard").then((m) => ({ default: m.UpdateCard }))
      : import("./App"),
);

// The first frame is already in the right language; a failed fetch still renders.
void loadLanguage(storedLocale()).finally(() =>
  ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
    <React.StrictMode>
      <SettingsProvider>
        <Suspense fallback={null}>
          <View />
        </Suspense>
      </SettingsProvider>
    </React.StrictMode>,
  ),
);
