// Copyright (c) 2026 AxthrowA. All rights reserved.
import { useCallback, useEffect, useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { intlLocale } from "../../i18n/locales";
import { addressRefused, plainHttpRemote } from "../../lib/address";
import { useSettings } from "../../context/SettingsContext";
import {
  WEBHOOK_EVENTS,
  lastDevices,
  pushSecretStatus,
  setPushSecret,
  testPush,
  testWebhook,
  snoozeAlerts,
  snoozedUntil,
  systemSounds,
  testMqtt,
  getNotificationStatus,
  setNotificationSoundFile,
  testNotificationSound,
} from "../../lib/bridge";
import type {
  DeviceReading,
  NotificationStatus,
  PushChannel,
  PushSecretName,
  PushSecretStatus,
  SoundKind,
} from "../../lib/bridge";

import { Choice, FIELD, PickRow, Section, SystemSoundSelect, Toggle } from "./controls";

const SNOOZE_CHOICES = [30, 60, 240] as const;

const asTime = (minutes: number) =>
  `${String(Math.floor(minutes / 60)).padStart(2, "0")}:${String(minutes % 60).padStart(2, "0")}`;

const fromTime = (value: string) => {
  const [hours, minutes] = value.split(":").map(Number);
  return Number.isInteger(hours) && Number.isInteger(minutes) ? hours * 60 + minutes : null;
};

/** Settings → Alerts → Snooze and quiet hours (src-tauri/src/notify.rs → held, quiet_now). */
function QuietSection({ visible }: { visible: boolean }) {
  const { t } = useTranslation();
  const { settings, update } = useSettings();
  const [until, setUntil] = useState(0);
  useEffect(() => {
    if (visible) void snoozedUntil().then((value) => setUntil(value ?? 0));
  }, [visible]);
  const snooze = (minutes: number) => void snoozeAlerts(minutes).then((value) => setUntil(value ?? 0));
  const quiet = settings.quietFrom != null && settings.quietTo != null;
  const timeField = (label: string, value: number | null, key: "quietFrom" | "quietTo") => (
    <label className="flex items-center gap-2">
      <span>{label}</span>
      <input
        type="time"
        className={FIELD}
        value={asTime(value ?? 0)}
        onChange={(event) => {
          const minutes = fromTime(event.target.value);
          if (minutes != null) void update({ [key]: minutes });
        }}
      />
    </label>
  );
  return (
    <Section title={t("snoozeTitle")} hint={t("snoozeHint")}>
      <div className="flex flex-wrap items-center gap-2 text-xs" role="group" aria-label={t("snoozeTitle")}>
        {SNOOZE_CHOICES.map((minutes) => (
          <Choice key={minutes} active={false} onClick={() => snooze(minutes)}>
            {t("snoozeFor", { minutes })}
          </Choice>
        ))}
        {until ? (
          <Choice active onClick={() => snooze(0)}>
            {t("snoozeEnd")}
          </Choice>
        ) : null}
      </div>
      <p className="mt-1 text-[11px] text-neutral-500" role="status">
        {until
          ? t("snoozedUntil", {
              time: new Date(until).toLocaleTimeString(intlLocale(settings.locale), { hour: "2-digit", minute: "2-digit" }),
            })
          : t("snoozeOff")}
      </p>
      <div className="mt-3">
        <Toggle
          label={t("quietHours")}
          hint={t("quietHoursHint")}
          checked={quiet}
          onChange={(value) => void update(value ? { quietFrom: 22 * 60, quietTo: 7 * 60 } : { quietFrom: null, quietTo: null })}
        />
      </div>
      {quiet ? (
        <div className="mt-2 flex flex-wrap gap-4 text-xs text-neutral-300">
          {timeField(t("quietFrom"), settings.quietFrom, "quietFrom")}
          {timeField(t("quietTo"), settings.quietTo, "quietTo")}
        </div>
      ) : null}
    </Section>
  );
}

/** One switch per device that has a history key: its toasts and phone alerts. */
function DeviceAlertsSection() {
  const { t } = useTranslation();
  const { settings, update } = useSettings();
  const [devices, setDevices] = useState<DeviceReading[]>([]);
  useEffect(() => {
    let cancelled = false;
    void lastDevices().then((snapshot) => {
      if (!cancelled) setDevices(snapshot?.devices ?? []);
    });
    return () => {
      cancelled = true;
    };
  }, []);
  const listed = devices.filter(
    (device, index, all) =>
      device.historyKey &&
      !Object.values(settings.hiddenDevices).includes(device.historyKey) &&
      all.findIndex((other) => other.historyKey === device.historyKey) === index,
  );
  if (listed.length === 0) return null;
  return (
    <Section title={t("deviceAlertsTitle")} hint={t("deviceAlertsHint")}>
      <div className="grid gap-2">
      {listed.map((device) => {
        const key = device.historyKey as string;
        const name = device.model.trim() || device.product.trim() || device.brandLabel;
        const muted = settings.mutedDevices.includes(key);
        return (
          <Toggle
            key={key}
            label={device.brandLabel !== "Device" ? `${device.brandLabel} · ${name}` : name}
            hint=""
            checked={!muted}
            onChange={(on) => {
              const others = settings.mutedDevices.filter((entry) => entry !== key);
              void update({ mutedDevices: on ? others : [...others, key] });
            }}
          />
        );
      })}
      </div>
    </Section>
  );
}

/** Settings → Alerts → Home Assistant over MQTT (src-tauri/src/mqtt.rs). */
function MqttSection() {
  const { t } = useTranslation();
  const { settings, update } = useSettings();
  const [host, setHost] = useState(settings.mqttHost);
  const [user, setUser] = useState(settings.mqttUser);
  const [saved, setSaved] = useState(false);
  const [result, setResult] = useState<{ ok: boolean; text: string } | null>(null);
  const [busy, setBusy] = useState(false);
  const refresh = useCallback(() => {
    void pushSecretStatus().then((status) => setSaved(!!status?.mqttPassword));
  }, []);
  useEffect(refresh, [refresh]);
  const test = async () => {
    setBusy(true);
    setResult(null);
    try {
      setResult({ ok: true, text: t("mqttTestOk", { count: await testMqtt() }) });
    } catch (error) {
      setResult({ ok: false, text: String(error) });
    } finally {
      setBusy(false);
    }
  };
  return (
    <Section title={t("mqttTitle")} hint={t("mqttHint")}>
      <div className="flex flex-wrap items-center gap-2 text-xs">
        <input
          spellCheck={false}
          placeholder="homeassistant.local"
          aria-label={t("mqttHost")}
          className={`${FIELD} min-w-0 flex-1 font-mono`}
          value={host}
          onChange={(event) => setHost(event.target.value)}
          onBlur={() => void update({ mqttHost: host.trim() })}
        />
        <input
          type="number"
          min={0}
          max={65535}
          placeholder={settings.mqttTls ? "8883" : "1883"}
          aria-label={t("mqttPort")}
          className={`${FIELD} w-20`}
          value={settings.mqttPort || ""}
          onChange={(event) => {
            const port = Number(event.target.value);
            if (Number.isInteger(port) && port >= 0 && port <= 65535) void update({ mqttPort: port });
          }}
        />
      </div>
      <div className="mt-2">
        <Toggle
          label={t("mqttTls")}
          hint={t("mqttTlsHint")}
          checked={settings.mqttTls}
          onChange={(value) => void update({ mqttTls: value })}
        />
      </div>
      {!settings.mqttTls && settings.mqttHost ? (
        <p className="mt-1 text-[11px] text-amber-400">{t("mqttPlainWarning")}</p>
      ) : null}
      <label className="mt-2 flex items-center justify-between gap-3 text-xs text-neutral-300">
        <span>{t("mqttUser")}</span>
        <input
          spellCheck={false}
          autoComplete="off"
          className={`${FIELD} max-w-[60%]`}
          value={user}
          onChange={(event) => setUser(event.target.value)}
          onBlur={() => void update({ mqttUser: user.trim() })}
        />
      </label>
      <SecretRow label={t("mqttPassword")} name="mqttPassword" saved={saved} onSaved={refresh} />
      <div className="mt-2 flex items-center gap-2 text-xs">
        <button
          type="button"
          disabled={busy || !settings.mqttHost}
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

const WEBHOOK_LABELS = {
  eighty: "webhookEighty",
  full: "webhookFull",
  low: "webhookLow",
  connected: "webhookConnected",
  disconnected: "webhookDisconnected",
} as const;

/** Settings → Alerts → Smart plug: an address told when a device reaches 80%
 *  or full, so a Home Assistant or plug bridge can switch the charger off. */
function WebhookSection() {
  const { t } = useTranslation();
  const { settings, update } = useSettings();
  // The address is a password (whoever has it can switch the plug), so it is
  // kept in Credential Manager: typed here once, then shown only as saved.
  const [draft, setDraft] = useState("");
  const [saved, setSaved] = useState(false);
  const [refused, setRefused] = useState(false);
  const [secretSaved, setSecretSaved] = useState(false);
  const [result, setResult] = useState<{ ok: boolean; text: string } | null>(null);
  const [busy, setBusy] = useState(false);
  const hintId = useId();
  const refreshSecret = useCallback(() => {
    void pushSecretStatus().then((status) => {
      setSaved(!!status?.webhookUrl);
      setRefused(!!status?.webhookRefused);
      setSecretSaved(!!status?.webhookSecret);
    });
  }, []);
  useEffect(refreshSecret, [refreshSecret]);

  const store = async (url: string) => {
    setResult(null);
    try {
      await setPushSecret("webhookUrl", url);
      setDraft("");
      setSaved(!!url);
      // Only an address that is called can be saved.
      setRefused(false);
    } catch (err) {
      setResult({ ok: false, text: String(err) });
    }
  };
  const commit = () => {
    const url = draft.trim();
    if (url) void store(url);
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
      <fieldset className="rounded-xl border border-white/5 bg-ink-800/60 px-3 py-2 text-xs text-neutral-300">
        <legend className="sr-only">{t("webhookTrigger")}</legend>
        <span>{t("webhookTrigger")}</span>
        <div className="mt-1.5 flex flex-wrap gap-x-4 gap-y-1.5">
          {WEBHOOK_EVENTS.map((event) => (
            <label key={event} className="flex items-center gap-1.5">
              <input
                type="checkbox"
                checked={settings.webhookEvents.includes(event)}
                onChange={(change) =>
                  // The list replaces the single trigger of older versions.
                  void update({
                    webhookTrigger: "off",
                    webhookEvents: change.target.checked
                      ? WEBHOOK_EVENTS.filter((e) => e === event || settings.webhookEvents.includes(e))
                      : settings.webhookEvents.filter((e) => e !== event),
                  })
                }
              />
              {t(WEBHOOK_LABELS[event])}
            </label>
          ))}
        </div>
      </fieldset>
      <div className="mt-2 flex flex-wrap items-start gap-2 text-xs">
        <textarea
          rows={2}
          spellCheck={false}
          placeholder={saved ? t("secretSaved") : "http://homeassistant.local:8123/api/webhook/…"}
          aria-label={t("webhookUrl")}
          aria-describedby={`${hintId}-urls`}
          className={`${FIELD} min-w-0 flex-1 resize-y font-mono`}
          value={draft}
          onChange={(event) => setDraft(event.target.value)}
          onBlur={commit}
        />
        <button
          type="button"
          disabled={busy || (!draft.trim() && !saved)}
          onClick={() => void test()}
          className="rounded-lg border border-white/10 px-2.5 py-1 transition hover:border-white/25 disabled:opacity-50"
        >
          {t("test")}
        </button>
        {saved ? (
          <button
            type="button"
            onClick={() => void store("")}
            className="rounded-lg border border-white/10 px-2.5 py-1 transition hover:border-white/25"
          >
            {t("remove")}
          </button>
        ) : null}
      </div>
      <p id={`${hintId}-urls`} className="mt-1 text-[11px] text-neutral-500">{t("webhookUrlsHint")}</p>
      {draft.split("\n").some(plainHttpRemote) ? <p className="mt-1 text-[11px] text-amber-400">{t("addressWarning")}</p> : null}
      {refused ? <p className="mt-1 text-[11px] text-amber-400">{t("webhookSavedWarning")}</p> : null}
      {result ? (
        <p className={`mt-1 whitespace-pre-line text-xs ${result.ok ? "text-emerald-400" : "text-red-400"}`} role="status">
          {result.text}
        </p>
      ) : null}
      <SecretRow label={t("webhookSecret")} name="webhookSecret" saved={secretSaved} onSaved={refreshSecret} />
      <p className="mt-1 text-[11px] text-neutral-500">{t("webhookSecretHint")}</p>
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
          {/* The rest of the rule waits for the saved value: a half-typed address is not a wrong one. */}
          {plainHttpRemote(serverDraft) || addressRefused(settings.ntfyServer) ? (
            <p className="mt-1 text-[11px] text-amber-400">{t("addressWarning")}</p>
          ) : null}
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

export function NotificationsTab() {
  const { t } = useTranslation();
  const { settings, update } = useSettings();
  const soundInput = useRef<HTMLInputElement>(null);
  const pendingKind = useRef<SoundKind>("full");
  const [soundError, setSoundError] = useState<Partial<Record<SoundKind, string>>>({});
  const [notificationStatus, setNotificationStatus] = useState<NotificationStatus | null>(null);
  const [sounds, setSounds] = useState<string[]>([]);
  useEffect(() => {
    let cancelled = false;
    void systemSounds().then((names) => {
      if (!cancelled && names) setSounds(names);
    });
    return () => {
      cancelled = true;
    };
  }, []);
  const statusRequest = useRef(0);

  const refreshNotificationStatus = useCallback(() => {
    const request = ++statusRequest.current;
    setNotificationStatus(null);
    void getNotificationStatus().then((status) => {
      if (request === statusRequest.current) setNotificationStatus(status ?? "unknown");
    });
  }, []);

  useEffect(() => {
    refreshNotificationStatus();
    return () => {
      statusRequest.current++;
    };
  }, [refreshNotificationStatus]);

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

  return (
    <>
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
          // With a file still in it, choosing the same one again fires no change.
          onClick={(event) => {
            event.currentTarget.value = "";
          }}
          onChange={(event) => void takeSound(event.target.files?.[0] ?? null)}
        />
      </Section>
      <div className="mt-5">
        <DeviceAlertsSection />
      </div>
      <div className="mt-5">
        <QuietSection visible />
      </div>
      <div className="mt-5">
        <PhoneSection visible />
      </div>
      <div className="mt-5">
        <WebhookSection />
      </div>
      <div className="mt-5">
        <MqttSection />
      </div>
    </>
  );
}
