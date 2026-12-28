// Copyright (c) 2026 AxthrowA. All rights reserved.
import { useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { intlLocale, LOCALES } from "../../i18n/locales";
import { POLL_OPTIONS } from "../../i18n/resources";
import { useSettings } from "../../context/SettingsContext";
import {
  createDeviceReport,
  deviceReportCanSend,
  deviceReportPreview,
  exportBackup,
  exportCsv,
  holdStoreWrites,
  importBackup,
  previewBackup,
  pushSecretStatus,
  setApiConfig,
  setGlobalShortcut,
  setPushSecret,
  sendDeviceReport,
} from "../../lib/bridge";
import { createRestore } from "../../lib/backupRestore";
import type { RestoreState } from "../../lib/backupRestore";
import { changesAnything, summaryLines } from "../../lib/backupSummary";
import { DEFAULT_SHORTCUT, acceleratorFrom } from "../../lib/shortcut";
import { useUpdates } from "../../hooks/useUpdates";
import { OWN_NOTES, noteLines } from "../../lib/releaseNotes";

import { Choice, Section, Toggle } from "./controls";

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
/**
 * Settings → General → "What leaves this PC": every connection Battery Hub
 * can make, where it goes and when, and one switch that stops them all
 * (src-tauri/src/net.rs). The local API only listens, so it is not here.
 */
const NETWORK_USES = [
  { id: "update", hosts: "api.github.com, github.com, release-assets.githubusercontent.com" },
  { id: "catalog", hosts: "github.com, release-assets.githubusercontent.com" },
  { id: "pictures", hosts: "" },
  { id: "push", hosts: "" },
  { id: "webhook", hosts: "" },
  { id: "mqtt", hosts: "" },
  { id: "report", hosts: "" },
] as const;

/** Settings → General → Backup (src-tauri/src/backup.rs). */
function BackupSection() {
  const { t } = useTranslation();
  const { settings, flush } = useSettings();
  const file = useRef<HTMLInputElement>(null);
  const importButton = useRef<HTMLButtonElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  const [saved, setSaved] = useState<{ ok: boolean; text: string } | null>(null);
  // The file's text and what importing it changes, until the user answers.
  const [state, setState] = useState<RestoreState>({ pending: null, busy: false, error: null });
  const latestFlush = useRef(flush);
  latestFlush.current = flush;
  const restore = useMemo(
    () =>
      createRestore(
        {
          flush: () => latestFlush.current(),
          preview: previewBackup,
          run: importBackup,
          hold: holdStoreWrites,
          // Every window reads its settings on load; start this one afresh.
          reload: () => window.location.reload(),
        },
        setState,
      ),
    [],
  );
  const { pending, busy } = state;
  const discard = () => {
    if (restore.cancel()) importButton.current?.focus();
  };

  useEffect(() => {
    if (pending) panel.current?.focus();
  }, [pending]);
  // What the panel compared against is gone once a setting changes.
  useEffect(() => {
    restore.settingsChanged();
  }, [settings, restore]);
  // While the import runs nothing else in the dialog can be used, and Escape
  // must not close it: the error, if there is one, is shown here.
  const importing = busy && pending !== null;
  useEffect(() => {
    if (!importing) return;
    // The whole window, so nothing behind the dialog can be reached either.
    const page = document.getElementById("root");
    page?.setAttribute("inert", "");
    // An inert page is hidden from screen readers, this line is not.
    const announce = document.createElement("div");
    announce.setAttribute("role", "status");
    announce.className = "sr-only";
    announce.textContent = t("backupRunning");
    document.body.append(announce);
    const escape = (event: KeyboardEvent) => {
      if (event.key === "Escape") event.preventDefault();
    };
    document.addEventListener("keydown", escape, true);
    return () => {
      page?.removeAttribute("inert");
      announce.remove();
      document.removeEventListener("keydown", escape, true);
      // A failed import leaves the panel gone and the keyboard nowhere.
      importButton.current?.focus();
    };
  }, [importing, t]);

  const save = async () => {
    restore.clearError();
    try {
      setSaved({ ok: true, text: t("backupSaved", { path: await exportBackup() }) });
    } catch (error) {
      setSaved({ ok: false, text: String(error) });
    }
  };
  const restoreFrom = async (chosen: File | null) => {
    if (!chosen) return;
    setSaved(null);
    await restore.choose(() => chosen.text());
    if (file.current) file.current.value = "";
  };
  const changes = pending ? changesAnything(pending.summary) : false;
  return (
    <Section title={t("backupTitle")} hint={t("backupHint")}>
      <div className="flex flex-wrap gap-2 text-xs">
        <button type="button" className="rounded-lg border border-white/10 px-2.5 py-1 transition hover:border-white/25" onClick={() => void save()}>
          {t("backupExport")}
        </button>
        <button
          ref={importButton}
          type="button"
          disabled={busy}
          className="rounded-lg border border-white/10 px-2.5 py-1 transition hover:border-white/25 disabled:opacity-50"
          onClick={() => file.current?.click()}
        >
          {t("backupImport")}
        </button>
        <input
          ref={file}
          type="file"
          accept="application/json,.json"
          className="hidden"
          onChange={(event) => void restoreFrom(event.target.files?.[0] ?? null)}
        />
      </div>
      {pending ? (
        <div
          ref={panel}
          tabIndex={-1}
          role="group"
          aria-labelledby="backup-summary-title"
          className="mt-2.5 rounded-lg border border-white/10 bg-black/20 p-2.5 outline-none"
          onKeyDown={(event) => {
            // Escape discards the preview and never reaches the settings dialog.
            if (event.key !== "Escape") return;
            event.preventDefault();
            discard();
          }}
        >
          <p id="backup-summary-title" className="text-xs font-medium text-neutral-200">
            {t("backupSummaryTitle")}
          </p>
          <ul className="mt-1.5 list-disc space-y-1 pl-4 text-xs text-neutral-300 [overflow-wrap:anywhere]">
            {summaryLines(pending.summary, t).map((line) => (
              <li key={line}>{line}</li>
            ))}
          </ul>
          <div className="mt-2 flex gap-2">
            <button
              type="button"
              disabled={busy}
              onClick={discard}
              className="rounded-lg border border-current/30 px-2.5 py-1 text-xs text-neutral-400 transition hover:border-current/60 disabled:opacity-50"
            >
              {changes ? t("backupCancel") : t("close")}
            </button>
            {changes ? (
              <button
                type="button"
                disabled={busy}
                onClick={() => void restore.confirm()}
                className="rounded-lg border border-current/30 px-2.5 py-1 text-xs text-emerald-300 transition hover:border-current/60 disabled:opacity-50"
              >
                {t("backupConfirm")}
              </button>
            ) : null}
          </div>
          {busy ? (
            <p className="mt-2 text-xs text-neutral-400" role="status">
              {t("backupRunning")}
            </p>
          ) : null}
        </div>
      ) : null}
      {state.error || saved ? (
        <p className={`mt-1 break-all text-xs ${!state.error && saved?.ok ? "text-emerald-400" : "text-red-400"}`} role="status">
          {state.error ?? saved?.text}
        </p>
      ) : null}
    </Section>
  );
}

/** Settings → General → Tray icons (src-tauri/src/tray.rs → device_icons). */
function TrayIconsSection() {
  const { t } = useTranslation();
  const { settings, update } = useSettings();
  return (
    <Section title={t("trayIconsTitle")} hint={t("trayIconsHint")}>
      <div className="flex flex-wrap gap-2" role="group" aria-label={t("trayIconsTitle")}>
        {(["single", "pinned", "all"] as const).map((mode) => (
          <Choice key={mode} active={settings.trayIcons === mode} onClick={() => void update({ trayIcons: mode })}>
            {t(`trayIcons_${mode}`)}
          </Choice>
        ))}
      </div>
      {settings.trayIcons !== "single" ? (
        <div className="mt-2">
          <Toggle
            label={t("trayKeepOffline")}
            hint={t("trayKeepOfflineHint")}
            checked={settings.trayKeepOffline}
            onChange={(value) => void update({ trayKeepOffline: value })}
          />
        </div>
      ) : null}
    </Section>
  );
}

function NetworkSection() {
  const { t } = useTranslation();
  const { settings, update } = useSettings();
  return (
    <Section title={t("networkTitle")} hint={t("networkHint")}>
      <Toggle
        label={t("offlineMode")}
        hint={t("offlineModeHint")}
        checked={settings.offline}
        onChange={(value) => void update({ offline: value })}
      />
      <ul className="mt-2 space-y-1.5 rounded-xl border border-white/5 bg-ink-800/60 px-3 py-2 text-xs text-neutral-300">
        {NETWORK_USES.map((use) => (
          <li key={use.id}>
            <div className="flex items-center justify-between gap-2">
              <span>{t(`network_${use.id}`)}</span>
              <span className={settings.offline ? "text-neutral-500" : "text-neutral-400"}>
                {settings.offline ? t("networkBlocked") : t(`network_${use.id}_when`)}
              </span>
            </div>
            <p className="break-words font-mono text-[11px] text-neutral-500">{use.hosts || t(`network_${use.id}_hosts`)}</p>
          </li>
        ))}
      </ul>
    </Section>
  );
}

function ApiSection() {
  const { t } = useTranslation();
  const { settings, update } = useSettings();
  const [portDraft, setPortDraft] = useState(String(settings.apiPort));
  const [error, setError] = useState<string | null>(null);
  // The token lives in Credential Manager. It is shown once, right after it
  // is made; afterwards Settings only knows whether one is set.
  const [hasToken, setHasToken] = useState(false);
  const [fresh, setFresh] = useState<string | null>(null);
  useEffect(() => setPortDraft(String(settings.apiPort)), [settings.apiPort]);
  useEffect(() => {
    void pushSecretStatus().then((status) => setHasToken(!!status?.apiToken));
  }, []);

  const apply = async (patch: { apiEnabled?: boolean; apiPort?: number }) => {
    const next = {
      apiEnabled: patch.apiEnabled ?? settings.apiEnabled,
      apiPort: patch.apiPort ?? settings.apiPort,
    };
    setError(null);
    try {
      await setApiConfig({ enabled: next.apiEnabled, port: next.apiPort });
      await update(next);
    } catch (err) {
      setError(t("apiRefused", { error: String(err) }));
      setPortDraft(String(settings.apiPort));
    }
  };

  const setToken = async (token: string) => {
    setError(null);
    try {
      await setPushSecret("apiToken", token);
      // The running server picks the new token up from Credential Manager.
      await setApiConfig({ enabled: settings.apiEnabled, port: settings.apiPort });
      setHasToken(!!token);
      setFresh(token || null);
    } catch (err) {
      setError(t("apiRefused", { error: String(err) }));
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
  const query = fresh ? `?token=${fresh}` : hasToken ? "?token=…" : "";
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
              onClick={() => void setToken(newToken())}
              className="rounded-lg border border-white/10 px-2 py-0.5 text-xs transition hover:border-white/25"
            >
              {t("apiTokenNew")}
            </button>
            {hasToken ? (
              <button
                type="button"
                onClick={() => void setToken("")}
                className="rounded-lg border border-white/10 px-2 py-0.5 text-xs transition hover:border-white/25"
              >
                {t("remove")}
              </button>
            ) : null}
          </div>
        </div>
        <p className="mt-1 break-all font-mono text-[11px] text-neutral-400">
          {fresh ?? (hasToken ? t("apiTokenStored") : t("apiTokenNone"))}
        </p>
        {fresh ? <p className="mt-1 text-[11px] text-amber-400">{t("apiTokenOnce")}</p> : null}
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
        <details className="mt-2.5 text-xs text-neutral-400">
          <summary className="cursor-pointer text-neutral-300">{t("whatsNew")}</summary>
          <ul className="mt-1.5 list-disc space-y-1 pl-4">
            {noteLines(OWN_NOTES, settings.locale).map((line) => (
              <li key={line}>{line}</li>
            ))}
          </ul>
        </details>
      </div>
    </Section>
  );
}

export function GeneralTab() {
  const { t } = useTranslation();
  const { settings, update } = useSettings();
  const [reportBusy, setReportBusy] = useState(false);
  const [reportResult, setReportResult] = useState<{ ok: boolean; text: string } | null>(null);

  // A build that knows the relay sends the report; one without only saves
  // it. Either way it is shown first.
  const [reportCanSend, setReportCanSend] = useState(false);
  const [reportConfirm, setReportConfirm] = useState(false);
  const [reportNames, setReportNames] = useState(false);
  const [reportPreview, setReportPreview] = useState("");
  useEffect(() => {
    void deviceReportCanSend().then(setReportCanSend).catch(() => setReportCanSend(false));
  }, []);
  // Busy while it is put together, so the text on show is always the report
  // the app kept last.
  const showReport = async (names: boolean) => {
    setReportNames(names);
    setReportPreview("");
    setReportResult(null);
    setReportConfirm(true);
    setReportBusy(true);
    try {
      setReportPreview(await deviceReportPreview(names));
    } catch (error) {
      setReportConfirm(false);
      setReportResult({ ok: false, text: String(error) });
    } finally {
      setReportBusy(false);
    }
  };
  const makeReport = async () => {
    setReportConfirm(false);
    setReportBusy(true);
    setReportResult(null);
    try {
      if (reportCanSend) {
        const outcome = await sendDeviceReport(reportNames);
        setReportResult(
          outcome.sent
            ? { ok: true, text: t("deviceReportSent", { path: outcome.path }) }
            : outcome.error
              ? { ok: false, text: t("deviceReportNotSent", { error: outcome.error, path: outcome.path }) }
              : { ok: true, text: t("deviceReportSaved", { path: outcome.path }) },
        );
      } else {
        const path = await createDeviceReport(reportNames, true);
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

  return (
    <>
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
        <NetworkSection />
      </div>

      <div className="mt-5">
        <TrayIconsSection />
      </div>

      <div className="mt-5">
        <BackupSection />
      </div>

      <div className="mt-5">
        <ExportSection />
      </div>

      <div className="mt-5">
      <Section title={t("deviceSupport")} hint={t("deviceSupportHint")}>
        <Toggle
          label={t("deviceReadOnly")}
          hint={t("deviceReadOnlyHint")}
          checked={settings.deviceReadOnly}
          onChange={(value) => void update({ deviceReadOnly: value })}
        />
        <Toggle
          label={t("experimentalDevices")}
          hint={t("experimentalDevicesHint")}
          checked={settings.experimentalDevices}
          onChange={(value) => void update({ experimentalDevices: value })}
        />
        <Toggle
          label={t("autoLearnDevices")}
          hint={t("autoLearnDevicesHint")}
          checked={settings.autoLearnDevices}
          onChange={(value) => void update({ autoLearnDevices: value })}
        />
        <div className="mt-3 rounded-xl border border-white/10 bg-ink-800 p-3.5">
          <p className="text-sm text-neutral-200">{t("deviceReport")}</p>
          <p className="mt-1 text-xs text-neutral-500">{t("deviceReportHint")}</p>
          {reportConfirm ? (
            <div className="mt-2.5 rounded-lg border border-white/10 bg-black/20 p-2.5">
              {reportCanSend ? <p className="text-xs text-neutral-300">{t("deviceReportConfirm")}</p> : null}
              <label className="mt-2 flex cursor-pointer items-center gap-2 text-xs text-neutral-300">
                <input
                  type="checkbox"
                  checked={reportNames}
                  disabled={reportBusy}
                  onChange={(event) => void showReport(event.target.checked)}
                />
                {t("deviceReportNames")}
              </label>
              <pre
                className="mt-2 max-h-40 overflow-auto rounded-md bg-black/40 p-2 font-mono text-[10px] text-neutral-300"
                tabIndex={0}
                aria-label={t("deviceReport")}
                aria-busy={reportBusy}
              >
                {reportPreview || t("deviceReportBusy")}
              </pre>
              <div className="mt-2 flex gap-2">
                <button
                  type="button"
                  disabled={reportBusy}
                  onClick={() => void makeReport()}
                  className="rounded-lg border border-current/30 px-2.5 py-1 text-xs text-emerald-300 transition hover:border-current/60 disabled:opacity-50"
                >
                  {reportCanSend ? t("deviceReportConfirmYes") : t("deviceReportCreate")}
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
              onClick={() => void showReport(false)}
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
    </>
  );
}
