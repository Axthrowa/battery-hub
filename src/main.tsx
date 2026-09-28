// Copyright (c) 2026 AxthrowA. All rights reserved.
import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { TrayPopover } from "./components/TrayPopover";
import { SettingsProvider, applyStoredTheme } from "./context/SettingsContext";
import "./i18n";
import "./styles.css";

applyStoredTheme();

const trayCard = window.location.hash === "#tray";

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <SettingsProvider>
      {trayCard ? <TrayPopover /> : <App />}
    </SettingsProvider>
  </React.StrictMode>,
);
