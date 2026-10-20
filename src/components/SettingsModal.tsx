// Copyright (c) 2026 AxthrowA. All rights reserved.
import type { CSSProperties, ReactNode } from "react";
import { useCallback, useEffect, useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { intlLocale, LOCALES } from "../i18n/locales";
import { useDialog } from "../hooks/useDialog";
import { ACCENTS, BACKGROUNDS, POLL_OPTIONS } from "../i18n/resources";
import type { Background } from "../i18n/resources";
import { useSettings } from "../context/SettingsContext";
import {
  createDeviceReport,
  deviceReportCanSend,
  exportCsv,
  forgetDetectedGame,
  pushSecretStatus,
  setApiConfig,
  setGlobalShortcut,
  setPushSecret,
  testPush,
  testWebhook,
  systemSounds,
  sendDeviceReport,
  getNotificationStatus,
  setNotificationSoundFile,
  testNotificationSound,
} from "../lib/bridge";
import type {
  NotificationStatus,
  PushChannel,
  PushSecretName,
  PushSecretStatus,
  SoundKind,
  WebhookTrigger,
} from "../lib/bridge";
import { DEFAULT_SHORTCUT, acceleratorFrom } from "../lib/shortcut";
import { DPI_MAX, DPI_MIN, RATE_CHOICES, dpiOrNull, validExe, withIgnored, withRule } from "../lib/gameProfile";
import { STANDARD_RATES } from "../lib/pollingRate";
import type { GameProfiles, GameRule } from "../lib/gameProfile";
import { useGameStatus } from "../hooks/useGameStatus";
import { useUpdates } from "../hooks/useUpdates";

import type { InterfaceTheme, Theme } from "../context/SettingsContext";

interface SettingsModalProps {
  open: boolean;
  onClose: () => void;
  /** Pick a picture and place it in the named frame — see `ImageCropModal`. */
  requestImage: (which: "background" | "devices") => Promise<string | null>;
}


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
] as const satisfies ReadonlyArray<{
  id: InterfaceTheme;
  labelKey: "uiClassic" | "uiGlass" | "uiStudio" | "uiCompact" | "uiMosaic" | "uiSignal" | "uiFolio";
  hintKey:
    | "uiClassicHint"
    | "uiGlassHint"
    | "uiStudioHint"
    | "uiCompactHint"
    | "uiMosaicHint"
    | "uiSignalHint"
    | "uiFolioHint";
}>;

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

function Section({ title, hint, children }: { title: string; hint?: string; children: ReactNode }) {
  return (
    <section className="settings-section mb-5">
      <p className="settings-section-title mb-1 text-xs font-medium tracking-wide text-neutral-400 uppercase">{title}</p>
      {hint ? <p className="settings-section-hint mb-2 text-xs text-neutral-500">{hint}</p> : <div className="mb-2" />}
      {children}
    </section>
  );
}

function Choice({
  active,
  onClick,
  children,
}: {
  active: boolean;
  onClick: () => void;
  children: ReactNode;
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      aria-pressed={active}
      className={`settings-choice rounded-xl border px-3 py-2.5 text-sm transition ${
        active
          ? "border-accent/60 bg-accent/15 text-accent"
          : "border-white/10 bg-ink-800 text-neutral-300 hover:border-white/25"
      }`}
    >
      {children}
    </button>
  );
}

/** One chosen-file row: what is in force, and the buttons that change it. */
function PickRow({
  label,
  hint,
  current,
  fallback,
  error,
  onChoose,
  onClear,
  onTest,
  chooseLabel,
  clearLabel,
  testLabel,
}: {
  label: string;
  hint?: string;
  current: string | null;
  fallback: string;
  error?: string | null;
  onChoose: () => void;
  onClear: () => void;
  onTest?: () => void;
  chooseLabel: string;
  clearLabel: string;
  testLabel: string;
}) {
  return (
    <div className="settings-pick mt-2 rounded-xl border border-white/10 bg-ink-800 p-3.5">
      <p className="text-sm text-neutral-200">{label}</p>
      {hint ? <p className="mt-0.5 text-xs text-neutral-500">{hint}</p> : null}
      <p className="mt-1.5 truncate text-xs text-neutral-400">{current ?? fallback}</p>
      {error ? <p className="mt-1 text-xs text-red-300">{error}</p> : null}
      <div className="mt-2.5 flex gap-2">
        <button
          type="button"
          onClick={onChoose}
          className="flex-1 rounded-lg border border-white/10 py-1.5 text-xs text-neutral-300 transition hover:border-white/25"
        >
          {chooseLabel}
        </button>
        {current ? (
          <button
            type="button"
            onClick={onClear}
            className="flex-1 rounded-lg border border-white/10 py-1.5 text-xs text-neutral-300 transition hover:border-white/25"
          >
            {clearLabel}
          </button>
        ) : null}
        {onTest ? (
          <button
            type="button"
            onClick={onTest}
            className="flex-1 rounded-lg border border-accent/40 py-1.5 text-xs text-accent transition hover:border-accent/70"
          >
            {testLabel}
          </button>
        ) : null}
      </div>
    </div>
  );
}

function Toggle({
  label,
  hint,
  checked,
  onChange,
}: {
  label: string;
  hint: string;
  checked: boolean;
  onChange: (value: boolean) => void;
}) {
  const id = useId();
  return (
    <label className="settings-toggle flex cursor-pointer items-center justify-between gap-3 rounded-xl border border-white/10 bg-ink-800 p-3.5">
      <span>
        <span id={`${id}-label`} className="block text-sm text-neutral-200">{label}</span>
        <span id={`${id}-hint`} className="block text-xs text-neutral-500">{hint}</span>
      </span>
      <span className="relative inline-flex shrink-0">
        <input
          type="checkbox"
          role="switch"
          aria-labelledby={`${id}-label`}
          aria-describedby={`${id}-hint`}
          className="peer sr-only"
          checked={checked}
          onChange={(event) => onChange(event.target.checked)}
        />
        <span className="h-6 w-11 rounded-full bg-ink-700 transition peer-checked:bg-accent/70" />
        <span className="knob absolute top-0.5 left-0.5 h-5 w-5 rounded-full bg-neutral-300 transition peer-checked:translate-x-5" />
      </span>
    </label>
  );
}

/** A Windows sound for one alert, played when no file of the user's is chosen. */
function SystemSoundSelect({
  label,
  value,
  options,
  defaultLabel,
  onChange,
}: {
  label: string;
  value: string | null;
  options: string[];
  defaultLabel: string;
  onChange: (value: string | null) => void;
}) {
  return (
    <label className="mt-1.5 flex items-center justify-between gap-3 rounded-xl border border-white/5 bg-ink-800/60 px-3 py-2 text-xs text-neutral-300">
      <span>{label}</span>
      <select
        className="max-w-[60%] rounded-lg border border-white/10 bg-ink-900 px-2 py-1 text-neutral-100 outline-none focus:border-accent/60"
        value={value ?? ""}
        onChange={(event) => onChange(event.target.value || null)}
      >
        <option value="">{defaultLabel}</option>
        {options.map((name) => (
          <option key={name} value={name}>
            {name}
          </option>
        ))}
      </select>
    </label>
  );
}

/** A random token for the local API: 24 bytes, URL-safe base64. */
function newToken(): string {
  const bytes = crypto.getRandomValues(new Uint8Array(24));
  return btoa(String.fromCharCode(...bytes)).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

/**
 * Settings → General → Local API. Every change goes to the tray first; only a
 * change it accepted is saved, so a port in use leaves the settings as they
 * were and says why.
 */
function ApiSection() {
  const { t } = useTranslation();
  const { settings, update } = useSettings();
  const [portDraft, setPortDraft] = useState(String(settings.apiPort));
  const [error, setError] = useState<string | null>(null);
  useEffect(() => setPortDraft(String(settings.apiPort)), [settings.apiPort]);

  const apply = async (patch: { apiEnabled?: boolean; apiPort?: number; apiToken?: string }) => {
    const next = {
      apiEnabled: patch.apiEnabled ?? settings.apiEnabled,
      apiPort: patch.apiPort ?? settings.apiPort,
      apiToken: patch.apiToken ?? settings.apiToken,
    };
    setError(null);
    try {
      await setApiConfig({ enabled: next.apiEnabled, port: next.apiPort, token: next.apiToken || null });
      await update(next);
    } catch (err) {
      setError(t("apiRefused", { error: String(err) }));
      setPortDraft(String(settings.apiPort));
    }
  };

  const commitPort = () => {
    const port = Math.round(Number(portDraft));
    if (!Number.isInteger(port) || port < 1024 || port > 65535) {
      setPortDraft(String(settings.apiPort));
      setError(t("apiPortRange"));
      return;
    }
    if (port !== settings.apiPort) void apply({ apiPort: port });
  };

  const base = `127.0.0.1:${settings.apiPort}`;
  const query = settings.apiToken ? `?token=${settings.apiToken}` : "";
  return (
    <Section title={t("apiTitle")} hint={t("apiHint")}>
      <Toggle
        label={t("apiEnabled")}
        hint={t("apiEnabledHint")}
        checked={settings.apiEnabled}
        onChange={(value) => void apply({ apiEnabled: value })}
      />
      <label className="mt-2 flex items-center justify-between gap-3 rounded-xl border border-white/5 bg-ink-800/60 px-3 py-2 text-xs text-neutral-300">
        <span>{t("apiPort")}</span>
        <input
          type="number"
          min={1024}
          max={65535}
          inputMode="numeric"
          className="w-24 rounded-lg border border-white/10 bg-ink-900 px-2 py-1 text-right tabular-nums text-neutral-100 outline-none focus:border-accent/60"
          value={portDraft}
          onChange={(event) => setPortDraft(event.target.value)}
          onBlur={commitPort}
          onKeyDown={(event) => {
            if (event.key === "Enter") commitPort();
          }}
        />
      </label>
      <div className="mt-2 rounded-xl border border-white/5 bg-ink-800/60 px-3 py-2 text-xs text-neutral-300">
        <div className="flex items-center justify-between gap-3">
          <span>{t("apiToken")}</span>
          <div className="flex gap-2">
            <button
              type="button"
              onClick={() => void apply({ apiToken: newToken() })}
              className="rounded-lg border border-white/10 px-2 py-0.5 text-xs transition hover:border-white/25"
            >
              {t("apiTokenNew")}
            </button>
            {settings.apiToken ? (
              <button
                type="button"
                onClick={() => void apply({ apiToken: "" })}
                className="rounded-lg border border-white/10 px-2 py-0.5 text-xs transition hover:border-white/25"
              >
                {t("remove")}
              </button>
            ) : null}
          </div>
        </div>
        <p className="mt-1 break-all font-mono text-[11px] text-neutral-400">{settings.apiToken || t("apiTokenNone")}</p>
      </div>
      {settings.apiEnabled ? (
        <p className="mt-2 break-all font-mono text-[11px] text-neutral-400">
          GET http://{base}/devices{query}
          <br />
          WS ws://{base}/events{query}
          <br />
          {t("apiOverlay")} http://{base}/overlay{query}
        </p>
      ) : null}
      {error ? (
        <p className="mt-2 text-xs text-red-400" role="status">
          {error}
        </p>
      ) : null}
    </Section>
  );
}

const FIELD =
  "rounded-lg border border-white/10 bg-ink-900 px-2 py-1 text-neutral-100 outline-none focus:border-accent/60";

/** A DPI box: empty means "leave the mouse's own". Saved on blur or Enter. */
function DpiField({ value, onChange, label }: { value: number | null; onChange: (dpi: number | null) => void; label: string }) {
  const { t } = useTranslation();
  const [draft, setDraft] = useState(value == null ? "" : String(value));
  useEffect(() => setDraft(value == null ? "" : String(value)), [value]);
  const commit = () => {
    const next = draft.trim() === "" ? null : dpiOrNull(Number(draft));
    setDraft(next == null ? "" : String(next));
    if (next !== value) onChange(next);
  };
  return (
    <input
      type="number"
      min={DPI_MIN}
      max={DPI_MAX}
      step={50}
      inputMode="numeric"
      aria-label={label}
      title={label}
      placeholder={t("gameDpiKeep")}
      className={`${FIELD} w-20 text-right tabular-nums`}
      value={draft}
      onChange={(event) => setDraft(event.target.value)}
      onBlur={commit}
      onKeyDown={(event) => {
        if (event.key === "Enter") commit();
      }}
    />
  );
}

function RateSelect({
  value,
  onChange,
  label,
  choices,
  keepLabel,
}: {
  value: number | null;
  onChange: (hz: number | null) => void;
  label: string;
  choices: readonly number[];
  keepLabel?: string;
}) {
  return (
    <select
      aria-label={label}
      title={label}
      className={FIELD}
      value={value ?? ""}
      onChange={(event) => onChange(event.target.value ? Number(event.target.value) : null)}
    >
      {keepLabel ? <option value="">{keepLabel}</option> : null}
      {choices.map((hz) => (
        <option key={hz} value={hz}>
          {hz} Hz
        </option>
      ))}
    </select>
  );
}

const ROW = "flex flex-wrap items-center gap-2 rounded-xl border border-white/5 bg-ink-800/60 px-3 py-2 text-xs text-neutral-300";

/** Settings → Games: rate and DPI per game, the desktop settings to go back
 *  to, and the games found on their own. */
function GameProfilesSection() {
  const { t } = useTranslation();
  const { settings, update } = useSettings();
  const status = useGameStatus();
  const profiles = settings.gameProfiles;
  const [draft, setDraft] = useState("");
  const [invalid, setInvalid] = useState(false);

  const save = (next: GameProfiles) => void update({ gameProfiles: next });
  const patch = (index: number, change: Partial<GameRule>) =>
    save({ ...profiles, rules: profiles.rules.map((rule, at) => (at === index ? { ...rule, ...change } : rule)) });
  const remove = (index: number) => save({ ...profiles, rules: profiles.rules.filter((_, at) => at !== index) });
  const add = (exe: string) => {
    const name = exe.trim();
    if (!validExe(name)) {
      setInvalid(true);
      return;
    }
    setInvalid(false);
    setDraft("");
    save(withRule(profiles, name));
  };
  const listed = (exe: string) => profiles.rules.some((rule) => rule.exe.toLowerCase() === exe.toLowerCase());
  const ignored = (exe: string) => profiles.ignored.some((e) => e.toLowerCase() === exe.toLowerCase());
  const detected = status.detected.filter((exe) => !listed(exe) && !ignored(exe));
  const front = status.lastForeground;
  const offerFront = front && validExe(front) && !listed(front);

  return (
    <Section title={t("gameProfiles")} hint={t("gameProfilesHint")}>
      <Toggle
        label={t("gameProfilesEnable")}
        hint={t("gameProfilesEnableHint")}
        checked={profiles.enabled}
        onChange={(value) => save({ ...profiles, enabled: value })}
      />

      <p className="mt-4 mb-1 text-xs text-neutral-400">{t("gameDesktopSettings")}</p>
      <div className={ROW}>
        <span className="min-w-0 flex-1">
          <span className="block text-neutral-200">{t("gameDesktopRate")}</span>
          <span className="block text-[11px] text-neutral-500">{t("gameDesktopHint")}</span>
        </span>
        <RateSelect
          label={t("gameRate")}
          value={profiles.desktopRateHz}
          choices={STANDARD_RATES}
          keepLabel={t("gameDesktopRestore")}
          onChange={(hz) => save({ ...profiles, desktopRateHz: hz })}
        />
        <DpiField label={t("gameDpi")} value={profiles.desktopDpi} onChange={(dpi) => save({ ...profiles, desktopDpi: dpi })} />
      </div>

      <div className="mt-4">
        <Toggle
          label={t("gameAutoDetect")}
          hint={t("gameAutoDetectHint")}
          checked={profiles.autoDetect}
          onChange={(value) => save({ ...profiles, autoDetect: value })}
        />
      </div>
      {profiles.autoDetect ? (
        <>
          <div className={`${ROW} mt-2`}>
            <span className="min-w-0 flex-1 text-neutral-200">{t("gameAutoProfile")}</span>
            <RateSelect
              label={t("gameRate")}
              value={profiles.autoRateHz}
              choices={RATE_CHOICES}
              onChange={(hz) => save({ ...profiles, autoRateHz: hz ?? 4000 })}
            />
            <DpiField label={t("gameDpi")} value={profiles.autoDpi} onChange={(dpi) => save({ ...profiles, autoDpi: dpi })} />
          </div>
          {detected.length ? (
            <>
              <p className="mt-3 mb-1 text-xs text-neutral-400">{t("gameDetected")}</p>
              <ul className="flex flex-col gap-1.5">
                {detected.map((exe) => (
                  <li key={exe} className={ROW}>
                    <span className="min-w-0 flex-1 truncate font-mono text-[11px] text-neutral-200">{exe}</span>
                    <button
                      type="button"
                      onClick={() => save(withRule(profiles, exe, true))}
                      className="rounded-lg border border-accent/40 px-2 py-0.5 text-xs text-accent transition hover:border-accent"
                    >
                      {t("gameCustomize")}
                    </button>
                    <button
                      type="button"
                      onClick={() => {
                        save(withIgnored(profiles, exe));
                        void forgetDetectedGame(exe);
                      }}
                      className="rounded-lg border border-white/10 px-2 py-0.5 text-xs transition hover:border-white/25"
                    >
                      {t("gameNotAGame")}
                    </button>
                  </li>
                ))}
              </ul>
            </>
          ) : null}
        </>
      ) : null}

      <p className="mt-4 mb-1 text-xs text-neutral-400">{t("gameRules")}</p>
      <div className="game-rule-head" aria-hidden>
        <span>{t("gameRate")}</span>
        <span>{t("gameDpi")}</span>
        <span>{t("gameMatchMinutes")}</span>
        <span />
      </div>
      <ul className="game-rules flex flex-col gap-1.5">
        {profiles.rules.map((rule, index) => (
          <li key={rule.exe} className={`${ROW} game-rule`}>
            <span className="min-w-0">
              <span className="block truncate text-neutral-200">{rule.label}</span>
              <span className="block truncate font-mono text-[11px] text-neutral-500">{rule.exe}</span>
            </span>
            <RateSelect
              label={`${rule.label} — ${t("gameRate")}`}
              value={rule.rateHz}
              choices={RATE_CHOICES}
              onChange={(hz) => patch(index, { rateHz: hz ?? 4000 })}
            />
            <DpiField label={`${rule.label} — ${t("gameDpi")}`} value={rule.dpi} onChange={(dpi) => patch(index, { dpi })} />
            <input
              type="number"
              min={1}
              max={240}
              inputMode="numeric"
              aria-label={`${rule.label} — ${t("gameMatchMinutes")}`}
              title={t("gameMatchMinutes")}
              className={`${FIELD} w-14 text-right tabular-nums`}
              value={rule.matchMinutes}
              onChange={(event) => {
                const minutes = Math.round(Number(event.target.value));
                if (minutes >= 1 && minutes <= 240) patch(index, { matchMinutes: minutes });
              }}
            />
            <button
              type="button"
              onClick={() => remove(index)}
              aria-label={`${rule.label} — ${t("remove")}`}
              className="rounded-lg border border-white/10 px-2 py-0.5 text-xs transition hover:border-white/25"
            >
              ✕
            </button>
          </li>
        ))}
      </ul>

      <form
        className="mt-2 flex flex-wrap items-center gap-2 text-xs"
        onSubmit={(event) => {
          event.preventDefault();
          add(draft);
        }}
      >
        <input
          className={`${FIELD} min-w-0 flex-1 font-mono`}
          placeholder={t("gameAddExe")}
          aria-label={t("gameAddExe")}
          value={draft}
          onChange={(event) => setDraft(event.target.value)}
        />
        <button type="submit" className="rounded-lg border border-white/10 px-2.5 py-1 transition hover:border-white/25">
          {t("gameAdd")}
        </button>
        {offerFront ? (
          <button
            type="button"
            onClick={() => add(front)}
            className="rounded-lg border border-accent/40 px-2.5 py-1 text-accent transition hover:border-accent"
          >
            {t("gameAddFront", { exe: front })}
          </button>
        ) : null}
      </form>
      {invalid ? (
        <p className="mt-1 text-xs text-red-400" role="status">
          {t("gameExeInvalid")}
        </p>
      ) : null}
      {profiles.ignored.length ? (
        <div className="mt-3 flex flex-wrap items-center gap-1.5 text-xs text-neutral-400">
          <span>{t("gameIgnored")}</span>
          {profiles.ignored.map((exe) => (
            <button
              key={exe}
              type="button"
              title={t("gameUnignore")}
              onClick={() => save({ ...profiles, ignored: profiles.ignored.filter((e) => e !== exe) })}
              className="rounded-full border border-white/10 px-2 py-0.5 font-mono text-[11px] transition hover:border-white/25"
            >
              {exe} ✕
            </button>
          ))}
        </div>
      ) : null}
      <p className="mt-2 text-xs text-neutral-500">{t("gameRateNote")}</p>
    </Section>
  );
}

/** Settings → Alerts → Smart plug: an address told when a device reaches 80%
 *  or full, so a Home Assistant or plug bridge can switch the charger off. */
function WebhookSection() {
  const { t } = useTranslation();
  const { settings, update } = useSettings();
  const [draft, setDraft] = useState(settings.webhookUrl);
  const [result, setResult] = useState<{ ok: boolean; text: string } | null>(null);
  const [busy, setBusy] = useState(false);
  useEffect(() => setDraft(settings.webhookUrl), [settings.webhookUrl]);

  const commit = () => {
    const url = draft.trim();
    if (url !== settings.webhookUrl) void update({ webhookUrl: url });
  };
  const test = async () => {
    setBusy(true);
    setResult(null);
    try {
      await testWebhook(draft.trim());
      setResult({ ok: true, text: t("webhookTestOk") });
    } catch (err) {
      setResult({ ok: false, text: String(err) });
    } finally {
      setBusy(false);
    }
  };

  return (
    <Section title={t("webhookTitle")} hint={t("webhookHint")}>
      <label className="flex items-center justify-between gap-3 rounded-xl border border-white/5 bg-ink-800/60 px-3 py-2 text-xs text-neutral-300">
        <span>{t("webhookTrigger")}</span>
        <select
          className={FIELD}
          value={settings.webhookTrigger}
          onChange={(event) => void update({ webhookTrigger: event.target.value as WebhookTrigger })}
        >
          <option value="off">{t("webhookOff")}</option>
          <option value="eighty">{t("webhookEighty")}</option>
          <option value="full">{t("webhookFull")}</option>
        </select>
      </label>
      <div className="mt-2 flex flex-wrap items-center gap-2 text-xs">
        <input
          type="url"
          inputMode="url"
          spellCheck={false}
          placeholder="http://homeassistant.local:8123/api/webhook/…"
          aria-label={t("webhookUrl")}
          className={`${FIELD} min-w-0 flex-1 font-mono`}
          value={draft}
          onChange={(event) => setDraft(event.target.value)}
          onBlur={commit}
          onKeyDown={(event) => {
            if (event.key === "Enter") commit();
          }}
        />
        <button
          type="button"
          disabled={busy || !draft.trim()}
          onClick={() => void test()}
          className="rounded-lg border border-white/10 px-2.5 py-1 transition hover:border-white/25 disabled:opacity-50"
        >
          {t("test")}
        </button>
      </div>
      {result ? (
        <p className={`mt-1 text-xs ${result.ok ? "text-emerald-400" : "text-red-400"}`} role="status">
          {result.text}
        </p>
      ) : null}
    </Section>
  );
}

/** One secret: typed once, stored in Credential Manager, then shown only as "saved". */
function SecretRow({
  label,
  name,
  saved,
  onSaved,
}: {
  label: string;
  name: PushSecretName;
  saved: boolean;
  onSaved: () => void;
}) {
  const { t } = useTranslation();
  const [draft, setDraft] = useState("");
  const [error, setError] = useState<string | null>(null);
  const save = async (value: string) => {
    setError(null);
    try {
      await setPushSecret(name, value);
      setDraft("");
      onSaved();
    } catch (err) {
      setError(String(err));
    }
  };
  return (
    <div className="mt-2 rounded-xl border border-white/5 bg-ink-800/60 px-3 py-2 text-xs text-neutral-300">
      <div className="flex items-center justify-between gap-2">
        <span>{label}</span>
        <span className={saved ? "text-emerald-400" : "text-neutral-500"}>{saved ? t("secretSaved") : t("secretNotSet")}</span>
      </div>
      <div className="mt-1.5 flex gap-2">
        <input
          type="password"
          autoComplete="off"
          spellCheck={false}
          aria-label={label}
          className="min-w-0 flex-1 rounded-lg border border-white/10 bg-ink-900 px-2 py-1 font-mono text-neutral-100 outline-none focus:border-accent/60"
          value={draft}
          onChange={(event) => setDraft(event.target.value)}
        />
        <button
          type="button"
          disabled={!draft.trim()}
          onClick={() => void save(draft)}
          className="rounded-lg border border-white/10 px-2 py-0.5 transition hover:border-white/25 disabled:opacity-50"
        >
          {t("secretSave")}
        </button>
        {saved ? (
          <button
            type="button"
            onClick={() => void save("")}
            className="rounded-lg border border-white/10 px-2 py-0.5 transition hover:border-white/25"
          >
            {t("remove")}
          </button>
        ) : null}
      </div>
      {error ? <p className="mt-1 text-red-400">{error}</p> : null}
    </div>
  );
}

/** Settings → Alerts → Phone: ntfy or Pushover, which alerts, and a test. */
function PhoneSection({ visible }: { visible: boolean }) {
  const { t } = useTranslation();
  const { settings, update } = useSettings();
  const [status, setStatus] = useState<PushSecretStatus | null>(null);
  const [result, setResult] = useState<{ ok: boolean; text: string } | null>(null);
  const [serverDraft, setServerDraft] = useState(settings.ntfyServer);
  useEffect(() => setServerDraft(settings.ntfyServer), [settings.ntfyServer]);
  const refresh = useCallback(() => {
    void pushSecretStatus().then((value) => setStatus(value));
  }, []);
  useEffect(() => {
    if (visible) refresh();
  }, [visible, refresh]);

  const test = async () => {
    setResult(null);
    try {
      await testPush();
      setResult({ ok: true, text: t("pushTestSent") });
    } catch (err) {
      setResult({ ok: false, text: String(err) });
    }
  };

  const channels: { id: PushChannel; label: string }[] = [
    { id: "off", label: t("pushOff") },
    { id: "ntfy", label: "ntfy" },
    { id: "pushover", label: "Pushover" },
  ];
  return (
    <Section title={t("pushTitle")} hint={t("pushHint")}>
      <div className="grid grid-cols-3 gap-2" role="group" aria-label={t("pushTitle")}>
        {channels.map((channel) => (
          <Choice
            key={channel.id}
            active={settings.pushChannel === channel.id}
            onClick={() => void update({ pushChannel: channel.id })}
          >
            {channel.label}
          </Choice>
        ))}
      </div>
      {settings.pushChannel === "ntfy" ? (
        <>
          <label className="mt-2 flex items-center justify-between gap-3 rounded-xl border border-white/5 bg-ink-800/60 px-3 py-2 text-xs text-neutral-300">
            <span>{t("ntfyServer")}</span>
            <input
              type="url"
              spellCheck={false}
              className="min-w-0 flex-1 rounded-lg border border-white/10 bg-ink-900 px-2 py-1 text-right font-mono text-neutral-100 outline-none focus:border-accent/60"
              value={serverDraft}
              onChange={(event) => setServerDraft(event.target.value)}
              onBlur={() => {
                const value = serverDraft.trim();
                if (/^https?:\/\/\S+$/.test(value)) void update({ ntfyServer: value });
                else setServerDraft(settings.ntfyServer);
              }}
            />
          </label>
          <SecretRow label={t("ntfyTopic")} name="ntfyTopic" saved={!!status?.ntfyTopic} onSaved={refresh} />
          <p className="mt-1 text-[11px] text-neutral-500">{t("ntfyTopicHint")}</p>
        </>
      ) : null}
      {settings.pushChannel === "pushover" ? (
        <>
          <SecretRow label={t("pushoverToken")} name="pushoverToken" saved={!!status?.pushoverToken} onSaved={refresh} />
          <SecretRow label={t("pushoverUser")} name="pushoverUser" saved={!!status?.pushoverUser} onSaved={refresh} />
        </>
      ) : null}
      {settings.pushChannel !== "off" ? (
        <>
          <div className="mt-2 space-y-2">
            <Toggle label={t("pushLow")} hint={t("pushLowHint")} checked={settings.pushLow} onChange={(value) => void update({ pushLow: value })} />
            <Toggle label={t("pushFull")} hint={t("pushFullHint")} checked={settings.pushFull} onChange={(value) => void update({ pushFull: value })} />
            <Toggle
              label={t("pushReminder")}
              hint={t("pushReminderHint")}
              checked={settings.pushReminder}
              onChange={(value) => void update({ pushReminder: value })}
            />
          </div>
          <button
            type="button"
            onClick={() => void test()}
            className="mt-2 rounded-lg border border-accent/40 px-2.5 py-1 text-xs text-accent transition hover:border-accent/70"
          >
            {t("pushTest")}
          </button>
          {result ? (
            <p className={`mt-2 text-xs ${result.ok ? "text-emerald-400" : "text-red-400"}`} role="status">
              {result.text}
            </p>
          ) : null}
        </>
      ) : null}
    </Section>
  );
}

/**
 * Settings → General: the global shortcut. "Change" listens for the next key
 * chord; the tray registers it, and if Windows refuses (another app holds it)
 * the old one stays and the reason is shown.
 */
function ShortcutSection() {
  const { t } = useTranslation();
  const { settings, update } = useSettings();
  const [listening, setListening] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const field = useRef<HTMLButtonElement>(null);

  const save = async (shortcut: string) => {
    setError(null);
    try {
      await setGlobalShortcut(shortcut);
      await update({ globalShortcut: shortcut });
    } catch (err) {
      setError(t("shortcutRefused", { error: String(err) }));
    }
  };

  return (
    <Section title={t("shortcutTitle")} hint={t("shortcutHint")}>
      <div className="flex flex-wrap items-center gap-2">
        <button
          ref={field}
          type="button"
          aria-label={t("shortcutChange")}
          onClick={() => {
            setListening(true);
            setError(null);
          }}
          onBlur={() => setListening(false)}
          onKeyDown={(event) => {
            if (!listening) return;
            event.preventDefault();
            if (event.key === "Escape") {
              setListening(false);
              return;
            }
            const accelerator = acceleratorFrom(event);
            if (!accelerator) return;
            setListening(false);
            void save(accelerator);
          }}
          className={`min-w-[9rem] rounded-lg border px-3 py-1.5 text-left font-mono text-xs transition ${
            listening ? "border-accent/70 text-accent" : "border-white/10 text-neutral-100 hover:border-white/25"
          }`}
        >
          {listening ? t("shortcutListening") : settings.globalShortcut || t("shortcutOff")}
        </button>
        <button
          type="button"
          onClick={() => void save(DEFAULT_SHORTCUT)}
          className="rounded-lg border border-white/10 px-2.5 py-1 text-xs text-neutral-300 transition hover:border-white/25"
        >
          {t("shortcutDefault")}
        </button>
        <button
          type="button"
          onClick={() => void save("")}
          className="rounded-lg border border-white/10 px-2.5 py-1 text-xs text-neutral-300 transition hover:border-white/25"
        >
          {t("shortcutTurnOff")}
        </button>
      </div>
      {error ? (
        <p className="mt-2 text-xs text-red-400" role="status">
          {error}
        </p>
      ) : null}
    </Section>
  );
}

/** Settings → General: every device's history and charge statistics as CSV. */
function ExportSection() {
  const { t } = useTranslation();
  const [result, setResult] = useState<{ ok: boolean; text: string } | null>(null);
  const run = async () => {
    setResult(null);
    try {
      const paths = await exportCsv();
      setResult({ ok: true, text: t("exportCsvDone", { path: paths[0] ?? "" }) });
    } catch (error) {
      setResult({ ok: false, text: String(error) });
    }
  };
  return (
    <Section title={t("dataTitle")} hint={t("exportCsvHint")}>
      <button
        type="button"
        onClick={() => void run()}
        className="rounded-lg border border-white/10 px-2.5 py-1 text-xs text-neutral-300 transition hover:border-white/25"
      >
        {t("exportCsvAll")}
      </button>
      {result ? (
        <p className={`mt-2 text-xs ${result.ok ? "text-emerald-400" : "text-red-400"}`} role="status">
          {result.text}
        </p>
      ) : null}
    </Section>
  );
}

/** Settings → General: the daily check switch, and checking or installing by hand. */
function UpdateSection() {
  const { t } = useTranslation();
  const { settings, update } = useSettings();
  const { status, phase, percent, error, busy, check, install } = useUpdates();

  const available = status?.available ?? null;
  const lastChecked = status?.lastCheckMs
    ? t("updateLastChecked", {
        time: new Date(status.lastCheckMs).toLocaleString(intlLocale(settings.locale)),
      })
    : t("updateNever");

  return (
    <Section title={t("updates")} hint={t("updatesHint")}>
      <Toggle
        label={t("autoUpdateCheck")}
        hint={t("autoUpdateCheckHint")}
        checked={settings.autoUpdateCheck}
        onChange={(value) => void update({ autoUpdateCheck: value })}
      />
      <div className="mt-2 rounded-xl border border-white/10 bg-ink-800 p-3.5" role="status">
        <p className="text-sm text-neutral-200">
          {available
            ? t("updateAvailable", { version: available.version, current: available.currentVersion })
            : t("updateUpToDate", { version: status?.currentVersion ?? "" })}
        </p>
        <p className="mt-0.5 text-xs text-neutral-500">{lastChecked}</p>
        {phase === "downloading" ? (
          <div className="update-progress mt-2" aria-label={t("updateDownloading", { percent: percent ?? 0 })}>
            <span style={{ width: `${percent ?? 4}%` }} />
          </div>
        ) : null}
        {available && status && !status.installable ? (
          <p className="mt-1 text-xs text-neutral-400">{t("updatePortableHint")}</p>
        ) : null}
        {error ? <p className="mt-1 text-xs text-red-300">{t("updateFailed", { error })}</p> : null}
        <div className="mt-2.5 flex gap-2">
          <button
            type="button"
            disabled={busy}
            onClick={() => void check()}
            className="flex-1 rounded-lg border border-white/10 py-1.5 text-xs text-neutral-300 transition hover:border-white/25 disabled:opacity-50"
          >
            {phase === "checking" ? t("updateChecking") : t("updateCheckNow")}
          </button>
          {available ? (
            <button
              type="button"
              disabled={busy}
              onClick={() => void install()}
              className="flex-1 rounded-lg border border-accent/40 py-1.5 text-xs text-accent transition hover:border-accent/70 disabled:opacity-50"
            >
              {phase === "downloading"
                ? t("updateDownloading", { percent: percent ?? 0 })
                : phase === "installing"
                  ? t("updateInstalling")
                  : status?.installable
                    ? t("updateInstall")
                    : t("updateDownloadPage")}
            </button>
          ) : null}
        </div>
      </div>
    </Section>
  );
}

export function SettingsModal({ open, onClose, requestImage }: SettingsModalProps) {
  const { t } = useTranslation();
  const { settings, update } = useSettings();
  const soundInput = useRef<HTMLInputElement>(null);
  const pendingKind = useRef<SoundKind>("full");
  const [soundError, setSoundError] = useState<Partial<Record<SoundKind, string>>>({});
  const [notificationStatus, setNotificationStatus] = useState<NotificationStatus | null>(null);
  const [activeTab, setActiveTab] = useState<SettingsTab>("appearance");
  const [sounds, setSounds] = useState<string[]>([]);
  useEffect(() => {
    if (!open || activeTab !== "notifications") return;
    let cancelled = false;
    void systemSounds().then((names) => {
      if (!cancelled && names) setSounds(names);
    });
    return () => {
      cancelled = true;
    };
  }, [open, activeTab]);
  const [reportBusy, setReportBusy] = useState(false);
  const [reportResult, setReportResult] = useState<{ ok: boolean; text: string } | null>(null);

  // A build with the developer's webhook sends the report (after asking);
  // one without only saves it.
  const [reportCanSend, setReportCanSend] = useState(false);
  const [reportConfirm, setReportConfirm] = useState(false);
  useEffect(() => {
    void deviceReportCanSend().then(setReportCanSend).catch(() => setReportCanSend(false));
  }, []);
  const makeReport = async () => {
    setReportConfirm(false);
    setReportBusy(true);
    setReportResult(null);
    try {
      if (reportCanSend) {
        const outcome = await sendDeviceReport();
        setReportResult(
          outcome.sent
            ? { ok: true, text: t("deviceReportSent", { path: outcome.path }) }
            : outcome.error
              ? { ok: false, text: t("deviceReportNotSent", { error: outcome.error, path: outcome.path }) }
              : { ok: true, text: t("deviceReportSaved", { path: outcome.path }) },
        );
      } else {
        const path = await createDeviceReport();
        setReportResult({ ok: true, text: t("deviceReportSaved", { path }) });
      }
    } catch (error) {
      setReportResult({ ok: false, text: String(error) });
    } finally {
      setReportBusy(false);
    }
  };
  const [pollDraft, setPollDraft] = useState(String(settings.pollSeconds));
  useEffect(() => setPollDraft(String(settings.pollSeconds)), [settings.pollSeconds]);
  const commitPoll = () => {
    const seconds = Math.round(Number(pollDraft));
    if (!Number.isFinite(seconds) || pollDraft.trim() === "") {
      setPollDraft(String(settings.pollSeconds));
      return;
    }
    const clamped = Math.min(3600, Math.max(5, seconds));
    setPollDraft(String(clamped));
    if (clamped !== settings.pollSeconds) void update({ pollSeconds: clamped });
  };
  const statusRequest = useRef(0);

  const refreshNotificationStatus = useCallback(() => {
    const request = ++statusRequest.current;
    setNotificationStatus(null);
    void getNotificationStatus().then((status) => {
      if (request === statusRequest.current) setNotificationStatus(status ?? "unknown");
    });
  }, []);

  useEffect(() => {
    if (!open || activeTab !== "notifications") return;
    refreshNotificationStatus();
    return () => {
      statusRequest.current++;
    };
  }, [open, activeTab, refreshNotificationStatus]);

  const chooseSound = (kind: SoundKind) => {
    pendingKind.current = kind;
    soundInput.current?.click();
  };

  // The file goes to Rust, which is what has to play it; only the name is kept
  // here, so the panel can say which one is in force.
  const takeSound = async (file: File | null) => {
    if (!file) return;
    const kind = pendingKind.current;
    setSoundError((prev) => ({ ...prev, [kind]: undefined }));
    const bytes = Array.from(new Uint8Array(await file.arrayBuffer()));
    const refused = await setNotificationSoundFile(kind, bytes);
    if (refused) {
      setSoundError((prev) => ({ ...prev, [kind]: refused }));
      return;
    }
    await update(kind === "full" ? { soundFileFull: file.name } : { soundFileLow: file.name });
  };

  const clearSound = async (kind: SoundKind) => {
    setSoundError((prev) => ({ ...prev, [kind]: undefined }));
    await setNotificationSoundFile(kind, null);
    await update(kind === "full" ? { soundFileFull: null } : { soundFileLow: null });
  };

  const chooseImage = async (which: "background" | "devices") => {
    const uri = await requestImage(which);
    if (uri) await update({ [which === "background" ? "backgroundImage" : "devicesImage"]: uri });
  };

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
          <div hidden={activeTab !== "general"}>
          <Section title={t("language")}>
            <div className="grid grid-cols-2 gap-2" role="group" aria-label={t("language")}>
              {LOCALES.map((item) => (
                <Choice
                  key={item.id}
                  active={settings.locale === item.id}
                  onClick={() => void update({ locale: item.id })}
                >
                  <span className="mr-2 text-xs font-semibold opacity-70" aria-hidden>{item.short}</span>
                  <span lang={item.id}>{item.name}</span>
                </Choice>
              ))}
            </div>
          </Section>
          </div>

          <div hidden={activeTab !== "appearance"}>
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
          </div>

          <div hidden={activeTab !== "general"}>
          <Section title={t("pollInterval")} hint={t("pollIntervalHint")}>
            <div className="grid grid-cols-4 gap-2">
              {POLL_OPTIONS.map((seconds) => (
                <Choice
                  key={seconds}
                  active={settings.pollSeconds === seconds}
                  onClick={() => void update({ pollSeconds: seconds })}
                >
                  <span className="tabular-nums">{seconds}</span>
                  <span className="ml-0.5 text-[10px] text-neutral-500">s</span>
                </Choice>
              ))}
            </div>
            <label className="mt-2 flex items-center justify-between gap-3 rounded-xl border border-white/5 bg-ink-800/60 px-3 py-2 text-xs text-neutral-300">
              <span>{t("pollCustom")}</span>
              <input
                type="number"
                min={5}
                max={3600}
                step={1}
                inputMode="numeric"
                className="w-20 rounded-lg border border-white/10 bg-ink-900 px-2 py-1 text-right tabular-nums text-neutral-100 outline-none focus:border-accent/60"
                value={pollDraft}
                onChange={(event) => setPollDraft(event.target.value)}
                onBlur={commitPoll}
                onKeyDown={(event) => {
                  if (event.key === "Enter") commitPoll();
                }}
              />
            </label>
          </Section>
          </div>

          <div hidden={activeTab !== "notifications"}>
          <Section title={t("notifications")}>
            <div
              role="status"
              className={`mb-2 rounded-xl border p-3 text-xs ${
                notificationStatus === "disabled"
                  ? "border-amber-400/40 bg-amber-400/10 text-amber-200"
                  : "border-white/10 bg-ink-800 text-neutral-400"
              }`}
            >
              <p>
                {t(
                  notificationStatus === "disabled"
                    ? "notificationStatusDisabled"
                    : notificationStatus === "enabled"
                      ? "notificationStatusEnabled"
                      : notificationStatus === "unknown"
                        ? "notificationStatusUnknown"
                        : "notificationStatusChecking",
                )}
              </p>
              <button
                type="button"
                onClick={refreshNotificationStatus}
                className="mt-2 rounded-lg border border-current/30 px-2.5 py-1 text-xs transition hover:border-current/60"
              >
                {t("notificationStatusRefresh")}
              </button>
            </div>
            <div className="space-y-2">
              <Toggle
                label={t("notifyFull")}
                hint={t("notifyFullHint")}
                checked={settings.notifyFull}
                onChange={(value) => void update({ notifyFull: value })}
              />
              <Toggle
                label={t("notifyEighty")}
                hint={t("notifyEightyHint")}
                checked={settings.notifyEighty}
                onChange={(value) => void update({ notifyEighty: value })}
              />
              <Toggle
                label={t("chargeReminder")}
                hint={t("chargeReminderHint")}
                checked={settings.chargeReminder}
                onChange={(value) => void update({ chargeReminder: value })}
              />
              <Toggle
                label={t("gameMode")}
                hint={t("gameModeHint")}
                checked={settings.gameMode}
                onChange={(value) => void update({ gameMode: value })}
              />
              <Toggle
                label={t("notificationSound")}
                hint={t("notificationSoundHint")}
                checked={settings.notificationSound}
                onChange={(value) => void update({ notificationSound: value })}
              />
            </div>

            <p className="mt-2 text-xs text-neutral-500">{t("soundFileHint")}</p>
            <PickRow
              label={t("soundFull")}
              current={settings.soundFileFull}
              fallback={settings.soundSystemFull ?? t("soundFileDefault")}
              error={soundError.full}
              onChoose={() => chooseSound("full")}
              onClear={() => void clearSound("full")}
              onTest={() => void testNotificationSound("full")}
              chooseLabel={t("choose")}
              clearLabel={t("remove")}
              testLabel={t("test")}
            />
            <SystemSoundSelect
              label={t("soundSystem")}
              value={settings.soundSystemFull}
              options={sounds}
              defaultLabel={t("soundSystemDefault")}
              onChange={(value) => void update({ soundSystemFull: value })}
            />
            <PickRow
              label={t("soundLow")}
              current={settings.soundFileLow}
              fallback={settings.soundSystemLow ?? t("soundFileDefault")}
              error={soundError.low}
              onChoose={() => chooseSound("low")}
              onClear={() => void clearSound("low")}
              onTest={() => void testNotificationSound("low")}
              chooseLabel={t("choose")}
              clearLabel={t("remove")}
              testLabel={t("test")}
            />
            <SystemSoundSelect
              label={t("soundSystem")}
              value={settings.soundSystemLow}
              options={sounds}
              defaultLabel={t("soundSystemDefault")}
              onChange={(value) => void update({ soundSystemLow: value })}
            />
            <input
              ref={soundInput}
              type="file"
              accept="audio/wav,.wav"
              className="hidden"
              onChange={(event) => void takeSound(event.target.files?.[0] ?? null)}
            />
          </Section>
          <div className="mt-5">
            <PhoneSection visible={open && activeTab === "notifications"} />
          </div>
          <div className="mt-5">
            <WebhookSection />
          </div>
          </div>

          <div hidden={activeTab !== "games"}>
            <GameProfilesSection />
          </div>

          <div hidden={activeTab !== "images"}>
          <Section title={t("images")}>
            <PickRow
              label={t("backgroundImage")}
              hint={t("imageAutoHint")}
              current={settings.backgroundImage ? t("imageSet") : null}
              fallback={t("imageNone")}
              onChoose={() => void chooseImage("background")}
              onClear={() => void update({ backgroundImage: null })}
              chooseLabel={t("choose")}
              clearLabel={t("remove")}
              testLabel={t("test")}
            />
            <PickRow
              label={t("devicesImage")}
              hint={t("imageAutoHint")}
              current={settings.devicesImage ? t("imageSet") : null}
              fallback={t("imageNone")}
              onChoose={() => void chooseImage("devices")}
              onClear={() => void update({ devicesImage: null })}
              chooseLabel={t("choose")}
              clearLabel={t("remove")}
              testLabel={t("test")}
            />
          </Section>
          </div>

          <div hidden={activeTab !== "general"}>
          <Toggle
            label={t("autostart")}
            hint={t("autostartHint")}
            checked={settings.autostart}
            onChange={(value) => void update({ autostart: value })}
          />

          <div className="mt-5">
            <UpdateSection />
          </div>

          <div className="mt-5">
            <ShortcutSection />
          </div>

          <div className="mt-5">
            <ApiSection />
          </div>

          <div className="mt-5">
            <ExportSection />
          </div>

          <div className="mt-5">
          <Section title={t("deviceSupport")} hint={t("deviceSupportHint")}>
            <Toggle
              label={t("experimentalDevices")}
              hint={t("experimentalDevicesHint")}
              checked={settings.experimentalDevices}
              onChange={(value) => void update({ experimentalDevices: value })}
            />
            <div className="mt-3 rounded-xl border border-white/10 bg-ink-800 p-3.5">
              <p className="text-sm text-neutral-200">{t("deviceReport")}</p>
              <p className="mt-1 text-xs text-neutral-500">{t("deviceReportHint")}</p>
              {reportConfirm ? (
                <div className="mt-2.5 rounded-lg border border-white/10 bg-black/20 p-2.5">
                  <p className="text-xs text-neutral-300">{t("deviceReportConfirm")}</p>
                  <div className="mt-2 flex gap-2">
                    <button
                      type="button"
                      onClick={() => void makeReport()}
                      className="rounded-lg border border-current/30 px-2.5 py-1 text-xs text-emerald-300 transition hover:border-current/60"
                    >
                      {t("deviceReportConfirmYes")}
                    </button>
                    <button
                      type="button"
                      onClick={() => setReportConfirm(false)}
                      className="rounded-lg border border-current/30 px-2.5 py-1 text-xs text-neutral-400 transition hover:border-current/60"
                    >
                      {t("deviceReportCancel")}
                    </button>
                  </div>
                </div>
              ) : (
                <button
                  type="button"
                  disabled={reportBusy}
                  onClick={() => (reportCanSend ? setReportConfirm(true) : void makeReport())}
                  className="mt-2.5 rounded-lg border border-current/30 px-2.5 py-1 text-xs text-neutral-300 transition hover:border-current/60 disabled:opacity-50"
                >
                  {reportBusy ? t("deviceReportBusy") : reportCanSend ? t("deviceReportSend") : t("deviceReportCreate")}
                </button>
              )}
              {reportResult ? (
                <p className={`mt-2 text-xs ${reportResult.ok ? "text-emerald-400" : "text-red-400"}`} role="status">
                  {reportResult.text}
                </p>
              ) : null}
            </div>
          </Section>
          </div>
          </div>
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
