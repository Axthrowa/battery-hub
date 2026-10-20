// Copyright (c) 2026 AxthrowA. All rights reserved.
import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { TrayPopover } from "./components/TrayPopover";
import { Hud } from "./components/Hud";
import { SettingsProvider, applyStoredTheme } from "./context/SettingsContext";
import "./i18n";
import "./styles.css";

applyStoredTheme();

const trayCard = window.location.hash === "#tray";
const hud = window.location.hash === "#hud";
// The HUD window is transparent: only its rows are painted.
if (hud) document.documentElement.classList.add("is-hud");

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <SettingsProvider>
      {trayCard ? <TrayPopover /> : hud ? <Hud /> : <App />}
    </SettingsProvider>
  </React.StrictMode>,
);
