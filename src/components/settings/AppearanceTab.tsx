// Copyright (c) 2026 AxthrowA. All rights reserved.
import { useEffect, useState } from "react";
import type { CSSProperties } from "react";
import { useTranslation } from "react-i18next";
import { ACCENTS, BACKGROUNDS, PALETTES } from "../../i18n/resources";
import type { Background, Palette } from "../../i18n/resources";
import { useSettings } from "../../context/SettingsContext";
import { lastDevices } from "../../lib/bridge";
import type { DeviceReading } from "../../lib/bridge";
import { deviceIdentity } from "../../lib/identity";

import type { InterfaceTheme, Theme } from "../../context/SettingsContext";

import { Choice, Section, Toggle } from "./controls";

// The tile shows the ground itself, drawn by the same CSS the window uses, so
// what is on the button is what the panel becomes.
const BACKGROUND_LABEL: Record<Background, "bgAurora" | "bgMesh" | "bgGrid" | "bgPlain"> = {
  aurora: "bgAurora",
  mesh: "bgMesh",
  grid: "bgGrid",
  plain: "bgPlain",
};

const THEMES: { id: Theme; labelKey: "themeSystem" | "themeDark" | "themeLight" }[] = [
  { id: "system", labelKey: "themeSystem" },
  { id: "dark", labelKey: "themeDark" },
  { id: "light", labelKey: "themeLight" },
];

const INTERFACE_THEMES = [
  { id: "classic", labelKey: "uiClassic", hintKey: "uiClassicHint" },
  { id: "glass", labelKey: "uiGlass", hintKey: "uiGlassHint" },
  { id: "studio", labelKey: "uiStudio", hintKey: "uiStudioHint" },
  { id: "compact", labelKey: "uiCompact", hintKey: "uiCompactHint" },
  { id: "mosaic", labelKey: "uiMosaic", hintKey: "uiMosaicHint" },
  { id: "signal", labelKey: "uiSignal", hintKey: "uiSignalHint" },
  { id: "folio", labelKey: "uiFolio", hintKey: "uiFolioHint" },
  { id: "neon", labelKey: "uiNeon", hintKey: "uiNeonHint" },
  { id: "zen", labelKey: "uiZen", hintKey: "uiZenHint" },
  { id: "hud", labelKey: "uiHud", hintKey: "uiHudHint" },
  { id: "brutal", labelKey: "uiBrutal", hintKey: "uiBrutalHint" },
] as const satisfies ReadonlyArray<{
  id: InterfaceTheme;
  labelKey: "uiClassic" | "uiGlass" | "uiStudio" | "uiCompact" | "uiMosaic" | "uiSignal" | "uiFolio" | "uiNeon" | "uiZen" | "uiHud" | "uiBrutal";
  hintKey:
    | "uiClassicHint"
    | "uiGlassHint"
    | "uiStudioHint"
    | "uiCompactHint"
    | "uiMosaicHint"
    | "uiSignalHint"
    | "uiFolioHint"
    | "uiNeonHint"
    | "uiZenHint"
    | "uiHudHint"
    | "uiBrutalHint";
}>;

const PALETTE_LABEL: Record<Palette, `palette${Capitalize<Palette>}`> = {
  default: "paletteDefault",
  midnight: "paletteMidnight",
  ember: "paletteEmber",
  forest: "paletteForest",
  sakura: "paletteSakura",
  nord: "paletteNord",
  synthwave: "paletteSynthwave",
  arcade: "paletteArcade",
  carbon: "paletteCarbon",
  royal: "paletteRoyal",
  crimson: "paletteCrimson",
};

/** HUD backgrounds offered beside the free colour picker. */
const HUD_COLORS = ["#080d14", "#000000", "#1e1b4b", "#14291f", "#2a1410", "#f3f4f6"];

export function AppearanceTab() {
  const { t } = useTranslation();
  const { settings, update } = useSettings();
  return (
    <>
      <Section title={t("theme")} hint={t("themeHint")}>
        <div className="grid grid-cols-3 gap-2">
          {THEMES.map((item) => (
            <Choice
              key={item.id}
              active={settings.theme === item.id}
              onClick={() => void update({ theme: item.id })}
            >
              {t(item.labelKey)}
            </Choice>
          ))}
        </div>
      </Section>

      <Section title={t("palette")} hint={t("paletteHint")}>
        <div className="grid grid-cols-4 gap-2">
          {PALETTES.map((item) => {
            const active = settings.palette === item.id;
            return (
              <button
                key={item.id}
                type="button"
                aria-pressed={active}
                // A theme brings its own accent; the swatches below still change it.
                onClick={() => void update({ palette: item.id, accent: item.accent })}
                className={`overflow-hidden rounded-xl border text-center transition ${
                  active ? "border-accent/60 bg-accent/10" : "border-white/10 bg-ink-800 hover:border-white/25"
                }`}
              >
                <span
                  className="palette-preview"
                  aria-hidden="true"
                  style={
                    {
                      "--p-from": item.swatch[0],
                      "--p-to": item.swatch[1],
                      "--p-accent": item.accent,
                    } as CSSProperties
                  }
                >
                  <span />
                  <span />
                </span>
                <span className={`block py-1.5 text-[11px] ${active ? "text-accent" : "text-neutral-400"}`}>
                  {t(PALETTE_LABEL[item.id])}
                </span>
              </button>
            );
          })}
        </div>
      </Section>

      <Section title={t("cardsPerRow")} hint={t("cardsPerRowHint")}>
        <div className="grid grid-cols-2 gap-2" role="group" aria-label={t("cardsPerRow")}>
          <Choice active={settings.deviceColumns === 1} onClick={() => void update({ deviceColumns: 1 })}>
            {t("oneCardPerRow")}
          </Choice>
          <Choice active={settings.deviceColumns === 2} onClick={() => void update({ deviceColumns: 2 })}>
            {t("twoCardsPerRow")}
          </Choice>
        </div>
      </Section>

      <Section title={t("interfaceTheme")} hint={t("interfaceThemeHint")}>
        <div className="grid grid-cols-2 gap-2">
          {INTERFACE_THEMES.map((item) => {
            const active = settings.interfaceTheme === item.id;
            return (
              <button
                key={item.id}
                type="button"
                aria-pressed={active}
                onClick={() => void update({ interfaceTheme: item.id })}
                className={`theme-option rounded-xl border p-2 text-left transition ${
                  active
                    ? "border-accent/60 bg-accent/10"
                    : "border-white/10 bg-ink-800 hover:border-white/25"
                }`}
              >
                <span
                  className={`interface-preview interface-preview-${item.id}`}
                  data-columns={settings.deviceColumns}
                  aria-hidden="true"
                >
                  <span className="interface-preview-header" />
                  <span className="interface-preview-card" />
                  {settings.deviceColumns === 2 ? <span className="interface-preview-card" /> : null}
                </span>
                <span className={`mt-2 block text-xs font-semibold ${active ? "text-accent" : "text-neutral-200"}`}>
                  {t(item.labelKey)}
                </span>
                <span className="mt-0.5 block text-[10px] text-neutral-500">{t(item.hintKey)}</span>
              </button>
            );
          })}
        </div>
        <div className="mt-3">
          <Toggle
            label={t("translucentPanels")}
            hint={t("translucentPanelsHint")}
            checked={settings.translucent}
            onChange={(value) => void update({ translucent: value })}
          />
        </div>
        <div className="mt-3">
          <Toggle
            label={t("hudEnabled")}
            hint={t("hudEnabledHint")}
            checked={settings.hudEnabled}
            onChange={(value) => void update({ hudEnabled: value })}
          />
          {settings.hudEnabled ? (
            <label className="mt-2 flex items-center justify-between gap-3 rounded-xl border border-white/5 bg-ink-800/60 px-3 py-2 text-xs text-neutral-300">
              <span>{t("hudOpacity")}</span>
              <input
                type="range"
                min={30}
                max={100}
                step={5}
                value={settings.hudOpacity}
                onChange={(event) => void update({ hudOpacity: Number(event.target.value) })}
                className="w-40 accent-[var(--color-accent)]"
              />
              <span className="w-9 text-right tabular-nums">%{settings.hudOpacity}</span>
            </label>
          ) : null}
          {settings.hudEnabled ? (
            <div className="mt-2 flex items-center justify-between gap-3 rounded-xl border border-white/5 bg-ink-800/60 px-3 py-2 text-xs text-neutral-300">
              <span>{t("hudColor")}</span>
              <div className="flex items-center gap-1.5" role="group" aria-label={t("hudColor")}>
                {HUD_COLORS.map((value) => (
                  <button
                    key={value}
                    type="button"
                    aria-label={value}
                    aria-pressed={settings.hudColor === value}
                    onClick={() => void update({ hudColor: value })}
                    className={`h-6 w-6 rounded-full ring-1 transition ${
                      settings.hudColor === value ? "ring-2 ring-neutral-100" : "ring-white/20 hover:ring-white/50"
                    }`}
                    style={{ backgroundColor: value }}
                  />
                ))}
                <input
                  type="color"
                  value={settings.hudColor}
                  onChange={(event) => {
                    // Only the number goes on: the input's raw text never reaches settings.
                    const rgb = parseInt(event.target.value.slice(1), 16);
                    if (Number.isInteger(rgb)) void update({ hudColor: `#${rgb.toString(16).padStart(6, "0")}` });
                  }}
                  aria-label={t("customColor")}
                  className="h-6 w-6 cursor-pointer rounded-full border-0 bg-transparent p-0"
                />
              </div>
            </div>
          ) : null}
          {settings.hudEnabled ? <HudDevicePicker /> : null}
        </div>
      </Section>

      <Section title={t("accentColor")}>
        <div className="flex flex-wrap gap-2.5">
          {ACCENTS.map((accent) => {
            const active = settings.accent === accent.value;
            return (
              <button
                key={accent.id}
                type="button"
                onClick={() => void update({ accent: accent.value })}
                aria-label={accent.id}
                aria-pressed={active}
                className={`accent-swatch h-9 w-9 rounded-full transition ${
                  active
                    ? "ring-2 ring-neutral-100 ring-offset-2 ring-offset-ink-900"
                    : "ring-1 ring-white/15 hover:ring-white/40"
                }`}
                style={{ "--swatch": accent.value } as CSSProperties}
              />
            );
          })}
          <label
            className="relative grid h-9 w-9 cursor-pointer place-items-center rounded-full ring-1 ring-white/15 transition hover:ring-white/40"
            title={t("customColor")}
            style={{ backgroundColor: "var(--color-ink-800)" }}
          >
            <span className="text-[15px] leading-none text-neutral-400">+</span>
            <input
              type="color"
              className="absolute inset-0 cursor-pointer opacity-0"
              value={settings.accent}
              onChange={(event) => void update({ accent: event.target.value })}
              aria-label={t("customColor")}
            />
          </label>
        </div>
      </Section>

      <Section title={t("background")}>
        <div className="grid grid-cols-4 gap-2">
          {BACKGROUNDS.map((id) => {
            const active = settings.background === id;
            return (
              <button
                key={id}
                type="button"
                onClick={() => void update({ background: id })}
                aria-pressed={active}
                className={`overflow-hidden rounded-xl border text-center transition ${
                  active
                    ? "border-accent/60 bg-accent/10"
                    : "border-white/10 bg-ink-800 hover:border-white/25"
                }`}
              >
                <span className={`ground-preview-${id} block h-11 w-full`} />
                <span
                  className={`block py-1.5 text-[11px] ${
                    active ? "text-accent" : "text-neutral-400"
                  }`}
                >
                  {t(BACKGROUND_LABEL[id])}
                </span>
              </button>
            );
          })}
        </div>
      </Section>
    </>
  );
}

/** Which devices the HUD shows: all the chosen ones, only the lowest battery, or one at a time. */
function HudDevicePicker() {
  const { t } = useTranslation();
  const { settings, update } = useSettings();
  const [devices, setDevices] = useState<DeviceReading[]>([]);
  useEffect(() => {
    void lastDevices().then((snapshot) => setDevices(snapshot?.devices.filter((device) => device.ok) ?? []));
  }, []);

  return (
    <div className="mt-2 grid gap-2 rounded-xl border border-white/5 bg-ink-800/60 px-3 py-2 text-xs text-neutral-300">
      <div className="flex items-center justify-between gap-3">
        <span>{t("hudShows")}</span>
        <div className="flex gap-1" role="group" aria-label={t("hudShows")}>
          {(["all", "lowest", "cycle"] as const).map((mode) => (
            <button
              key={mode}
              type="button"
              aria-pressed={settings.hudMode === mode}
              onClick={() => void update({ hudMode: mode })}
              className={`rounded-lg px-2.5 py-1 transition ${
                settings.hudMode === mode ? "bg-[var(--color-accent)] text-black" : "bg-white/5 hover:bg-white/10"
              }`}
            >
              {t(mode === "all" ? "hudShowsChosen" : mode === "lowest" ? "hudShowsLowest" : "hudShowsCycle")}
            </button>
          ))}
        </div>
      </div>
      {settings.hudMode !== "all" ? (
        <span className="text-[10px] text-neutral-500">
          {t(settings.hudMode === "lowest" ? "hudShowsLowestHint" : "hudShowsCycleHint")}
        </span>
      ) : null}
      {devices.length > 0 ? (
        <div className="grid gap-1">
          {devices.map((device) => {
            const id = deviceIdentity(device);
            const on = !settings.hudHidden.includes(id);
            return (
              <label key={id} className="flex cursor-pointer items-center gap-2">
                <input
                  type="checkbox"
                  checked={on}
                  onChange={() =>
                    void update({
                      hudHidden: on ? [...settings.hudHidden, id] : settings.hudHidden.filter((item) => item !== id),
                    })
                  }
                  className="accent-[var(--color-accent)]"
                />
                <span className="truncate">{device.model.trim() || device.product.trim() || device.brandLabel}</span>
              </label>
            );
          })}
        </div>
      ) : null}
    </div>
  );
}
