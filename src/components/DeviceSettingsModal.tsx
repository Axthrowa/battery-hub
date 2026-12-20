// Copyright (c) 2026 AxthrowA. All rights reserved.
import { useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { useDialog } from "../hooks/useDialog";
import { useSettings } from "../context/SettingsContext";
import {
  audioOutputs,
  firmwareStatus,
  openVendorApp,
  razerHeadsetSettings,
  setMouseSetting,
  setRazerHeadsetSettings,
  startFirmwareUpdate,
} from "../lib/bridge";
import type { FirmwareInfo } from "../lib/bridge";
import type {
  AnalogButton,
  AnalogChange,
  AudioOutput,
  DeviceReading,
  MouseChange,
  MouseConfig,
  RazerHeadsetSettings,
} from "../lib/bridge";
import { deviceCapabilities } from "../lib/capabilities";
import { deviceIdentity } from "../lib/identity";
import { dpiBounds, snapDpi } from "../lib/mouseDpi";

interface DeviceSettingsModalProps {
  device: DeviceReading | null;
  onClose: () => void;
}

/** Sensor, report rate and analog buttons, as the mouse reported them. */
function MouseSection({ config }: { config: MouseConfig }) {
  const { t } = useTranslation();
  const [stage, setStage] = useState<number | null>(null);
  const [dpi, setDpi] = useState<number | null>(null);
  const [rate, setRate] = useState<number | null>(null);
  const [buttons, setButtons] = useState<AnalogButton[]>([]);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<{ ok: boolean; text: string } | null>(null);

  // Start from what the mouse holds; a different mouse mounts a new section.
  useEffect(() => {
    setStage(config.stage ?? null);
    setDpi(config.dpi ?? null);
    setRate(config.pollingHz ?? null);
    setButtons(config.buttons ?? []);
    setMessage(null);
  }, [config.target]);

  const bounds = useMemo(() => dpiBounds(config.dpiRanges), [config]);
  const hasStages = config.stages.length > 0 && stage !== null;

  const pickStage = (slot: number) => {
    setStage(slot);
    const value = config.stages[slot];
    if (value) setDpi(value);
  };

  // Only what differs from the mouse is sent; the rest stays untouched.
  const change: MouseChange = {};
  if (rate !== null && rate !== config.pollingHz) change.pollingHz = rate;
  if (hasStages && stage !== config.stage) change.stage = stage;
  const baseline = hasStages ? config.stages[stage] || null : config.dpi;
  if (dpi !== null && dpi !== baseline) change.dpi = dpi;
  // One change per analog button, again only for what moved.
  const buttonChanges: AnalogChange[] = buttons.flatMap((button, index) => {
    const was = config.buttons[index];
    if (!was) return [];
    const edit: AnalogChange = { index };
    if (button.actuation !== was.actuation) edit.actuation = button.actuation;
    if (button.rapidTrigger !== was.rapidTrigger) edit.rapidTrigger = button.rapidTrigger;
    if (button.haptics !== was.haptics) edit.haptics = button.haptics;
    return Object.keys(edit).length > 1 ? [edit] : [];
  });
  const sensorDirty = Object.keys(change).length > 0;
  const dirty = sensorDirty || buttonChanges.length > 0;

  const tune = (index: number, field: "actuation" | "rapidTrigger" | "haptics", value: number) =>
    setButtons((current) => current.map((button, i) => (i === index ? { ...button, [field]: value } : button)));

  const apply = async (changes: MouseChange[]) => {
    setBusy(true);
    setMessage(null);
    try {
      let updated: MouseConfig | null = null;
      for (const one of changes) {
        updated = await setMouseSetting(config.target, one);
      }
      if (!updated) return;
      setStage(updated.stage ?? null);
      setDpi(updated.dpi ?? null);
      setRate(updated.pollingHz ?? null);
      setButtons(updated.buttons);
      setMessage({ ok: true, text: t("mouseApplied") });
    } catch (error) {
      setMessage({ ok: false, text: `${t("mouseFailed")} ${String(error)}` });
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="mouse-settings">
      {config.pollingChoices.length > 0 ? (
        <section>
          <h3>{t("pollingRate")}</h3>
          <div className="mouse-choice-row" role="radiogroup" aria-label={t("pollingRate")}>
            {config.pollingChoices.map((hz) => (
              <button
                key={hz}
                type="button"
                role="radio"
                aria-checked={rate === hz}
                className={rate === hz ? "is-active" : undefined}
                onClick={() => setRate(hz)}
              >
                {hz >= 1000 ? `${hz / 1000}K` : hz}
              </button>
            ))}
          </div>
        </section>
      ) : null}

      {hasStages ? (
        <section>
          <h3>{t("dpiStages")}</h3>
          <div className="mouse-choice-row" role="radiogroup" aria-label={t("dpiStages")}>
            {config.stages.map((value, slot) =>
              value === 0 ? null : (
                <button
                  key={slot}
                  type="button"
                  role="radio"
                  aria-checked={stage === slot}
                  className={stage === slot ? "is-active" : undefined}
                  // No accepted DPI values: a model that is shown but not changed.
                  disabled={!bounds}
                  onClick={() => pickStage(slot)}
                >
                  {slot === stage && dpi !== null ? dpi : value}
                </button>
              ),
            )}
          </div>
        </section>
      ) : null}

      {bounds && dpi !== null ? (
        <section>
          <h3>{hasStages ? t("dpiOfStage", { stage: (stage ?? 0) + 1 }) : "DPI"}</h3>
          <div className="mouse-dpi">
            <input
              type="range"
              min={bounds.min}
              max={bounds.max}
              step={bounds.step}
              value={dpi}
              aria-label="DPI"
              onChange={(event) => setDpi(snapDpi(config.dpiRanges, Number(event.target.value)))}
            />
            <input
              type="number"
              min={bounds.min}
              max={bounds.max}
              step={bounds.step}
              value={dpi}
              aria-label="DPI"
              onChange={(event) => setDpi(Number(event.target.value) || bounds.min)}
              onBlur={() => setDpi(snapDpi(config.dpiRanges, dpi))}
            />
          </div>
        </section>
      ) : null}

      {buttons.length > 0 ? (
        <section>
          <h3>{t("hitsTitle")}</h3>
          <div className="mouse-buttons">
            {buttons.map((button, index) => (
              <fieldset key={index} className="mouse-button">
                <legend>{index === 0 ? t("leftButton") : t("rightButton")}</legend>
                {(
                  [
                    ["actuation", t("actuationPoint"), 1, button.maxActuation],
                    ["rapidTrigger", t("rapidTrigger"), 1, button.maxRapidTrigger],
                    ["haptics", t("clickHaptics"), 0, button.maxHaptics],
                  ] as const
                ).map(([field, label, min, max]) => (
                  <label key={field} className="mouse-slider">
                    <span>{label}</span>
                    <input
                      type="range"
                      min={min}
                      max={max}
                      step={1}
                      value={button[field]}
                      onChange={(event) => tune(index, field, Number(event.target.value))}
                    />
                    <output>
                      {field === "haptics" && button[field] === 0 ? t("off") : `${button[field]}/${max}`}
                    </output>
                  </label>
                ))}
              </fieldset>
            ))}
          </div>
        </section>
      ) : null}

      {!config.verified ? <p className="mouse-note is-warning">{t("mouseUnverified")}</p> : null}
      {config.volatile ? (
        <>
          <p className="mouse-note">{t("mouseVolatile")}</p>
          <button type="button" className="mouse-apply" disabled={busy} onClick={() => void apply([{ onboard: true }])}>
            {t("mouseOnboard")}
          </button>
        </>
      ) : null}
      {message ? (
        <p className={`mouse-note ${message.ok ? "is-ok" : "is-error"}`} role="status">
          {message.text}
        </p>
      ) : null}

      <button
        type="button"
        className="mouse-apply"
        disabled={!dirty || busy}
        onClick={() => void apply([...(sensorDirty ? [change] : []), ...buttonChanges.map((button) => ({ button }))])}
      >
        {busy ? t("mouseApplying") : t("mouseApply")}
      </button>
    </div>
  );
}

const RAZER_VID = 0x1532;
const EQ_PRESETS = [
  [0, "eqPresetDefault"],
  [7, "eqPresetGame"],
  [8, "eqPresetMusic"],
  [9, "eqPresetMovie"],
  [255, "eqPresetCustom"],
] as const;
const ESPORTS_PRESETS = [
  [250, "Apex Legends"],
  [251, "CS2"],
  [252, "Valorant"],
  [253, "Fortnite"],
  [254, "Call of Duty"],
] as const;
const EQ_FREQS = ["31", "63", "125", "250", "500", "1K", "2K", "4K", "8K", "16K"];
const AUTO_OFF = [0, 5, 10, 15, 30, 45, 60];
const MIC_PRESETS = [
  [0, "micPresetDefault"],
  [1, "micPresetBoost"],
  [2, "micPresetBroadcast"],
  [3, "micPresetConference"],
] as const;
const MIC_SENSITIVITY = ["off", "micLow", "micHigh"] as const;

function ChoiceRow<T extends number>({
  label,
  value,
  choices,
  disabled,
  refused,
  onPick,
}: {
  label: string;
  value: T;
  choices: readonly (readonly [T, string])[];
  disabled?: boolean;
  refused?: ReadonlySet<number>;
  onPick: (value: T) => void;
}) {
  return (
    <div className="mouse-choice-row" role="radiogroup" aria-label={label}>
      {choices.map(([choice, text]) => (
        <button
          key={choice}
          type="button"
          role="radio"
          aria-checked={value === choice}
          className={value === choice ? "is-active" : undefined}
          disabled={disabled || refused?.has(choice)}
          onClick={() => onPick(choice)}
        >
          {text}
        </button>
      ))}
    </div>
  );
}

/**
 * What a Razer headset keeps in its own firmware, read when the window opens.
 * The headset is asked for every setting Synapse knows; only those it answered
 * are drawn.
 */
/**
 * The firmware version, and updates through the vendor's own app: G HUB
 * reports and installs them for Logitech; other brands open their app.
 */
function FirmwareSection({ device, name }: { device: DeviceReading; name: string }) {
  const { t } = useTranslation();
  const [info, setInfo] = useState<FirmwareInfo | null>(null);
  const [busy, setBusy] = useState(false);
  const [confirming, setConfirming] = useState(false);
  const [message, setMessage] = useState<string | null>(null);

  const load = (check: boolean) =>
    firmwareStatus(device.brandLabel, device.productId, name, check)
      .then(setInfo)
      .catch((err: unknown) => setMessage(String(err)));

  useEffect(() => {
    void load(false);
    // eslint-disable-next-line react-hooks/exhaustive-deps -- once per device; the key remounts it
  }, []);

  const ghub = info?.ghub ?? null;
  const updating = ghub?.state === "STATE_IN_PROGRESS";
  // G HUB moves through the update on its own; follow it while it runs.
  useEffect(() => {
    if (!updating) return;
    const timer = window.setInterval(() => void load(false), 3000);
    return () => window.clearInterval(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps -- load reads only props
  }, [updating]);

  const check = async () => {
    setBusy(true);
    setMessage(null);
    await load(true);
    // G HUB answers a check a moment later.
    window.setTimeout(() => void load(false).finally(() => setBusy(false)), 4000);
  };

  const start = async () => {
    setConfirming(false);
    setBusy(true);
    setMessage(null);
    try {
      await startFirmwareUpdate(device.productId, name);
      await load(false);
    } catch (err) {
      setMessage(String(err));
    } finally {
      setBusy(false);
    }
  };

  const current = ghub?.current ?? device.firmware;
  const blocker =
    ghub && ghub.blocker !== "BLOCKER_NONE" && ghub.blocker !== "BLOCKER_INVALID"
      ? t(ghub.blocker === "BLOCKER_CONNECT_USB" ? "firmwareNeedsUsb" : ghub.blocker === "BLOCKER_LOW_BATTERY" ? "firmwareLowBattery" : "firmwareBlocked")
      : null;
  return (
    <section className="device-settings-section">
      <h3>{t("firmware")}</h3>
      <p className="device-settings-row">
        <span>{t("firmwareCurrent")}</span>
        <span className="font-mono">{current ?? "—"}</span>
      </p>
      {ghub ? (
        <>
          <p className="mouse-note">
            {updating
              ? t("firmwareUpdating")
              : ghub.available
                ? t("firmwareAvailable", { version: ghub.available })
                : t("firmwareUpToDate")}
          </p>
          {blocker && ghub.available ? <p className="mouse-note">{blocker}</p> : null}
          <div className="flex flex-wrap gap-2">
            <button type="button" className="mouse-apply" disabled={busy || updating} onClick={() => void check()}>
              {busy && !confirming ? t("firmwareChecking") : t("firmwareCheck")}
            </button>
            {ghub.available && !updating ? (
              confirming ? (
                <button type="button" className="mouse-apply" disabled={busy} onClick={() => void start()}>
                  {t("firmwareConfirm")}
                </button>
              ) : (
                <button type="button" className="mouse-apply" disabled={busy || !!blocker} onClick={() => setConfirming(true)}>
                  {t("firmwareUpdate")}
                </button>
              )
            ) : null}
          </div>
          {confirming ? <p className="mouse-note">{t("firmwareConfirmHint")}</p> : null}
        </>
      ) : info?.vendorApp ? (
        <div className="flex flex-wrap items-center gap-2">
          <button type="button" className="mouse-apply" onClick={() => void openVendorApp(device.brandLabel).catch((err: unknown) => setMessage(String(err)))}>
            {t("firmwareOpenApp", { app: info.vendorApp })}
          </button>
          <span className="mouse-note">{t("firmwareOpenAppHint")}</span>
        </div>
      ) : info ? (
        <p className="mouse-note">{t("firmwareNoApp")}</p>
      ) : null}
      {message ? <p className="mouse-note is-error" role="status">{message}</p> : null}
    </section>
  );
}

function RazerHeadsetSection({ productId }: { productId: number }) {
  const { t } = useTranslation();
  const [held, setHeld] = useState<RazerHeadsetSettings | null>(null);
  const [draft, setDraft] = useState<RazerHeadsetSettings | null>(null);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<{ ok: boolean; text: string } | null>(null);
  // Presets this headset turned down, so they are not offered again.
  const [refused, setRefused] = useState<ReadonlySet<number>>(new Set());

  useEffect(() => {
    let live = true;
    razerHeadsetSettings(productId)
      .then((read) => {
        if (!live) return;
        setHeld(read);
        setDraft(read);
      })
      .catch((error) => live && setMessage({ ok: false, text: `${t("headsetReadFailed")} ${String(error)}` }));
    return () => {
      live = false;
    };
  }, [productId, t]);

  if (!draft || !held) {
    return (
      <section className="device-settings-section">
        <h3>{t("headsetTitle")}</h3>
        <p className={`mouse-note ${message ? "is-error" : ""}`} role="status">
          {message?.text ?? t("headsetReading")}
        </p>
      </section>
    );
  }

  const change = (patch: Partial<RazerHeadsetSettings>) => setDraft({ ...draft, ...patch });
  // Shaping the bands is choosing the custom preset, and the headset's own equalizer with it.
  const tuneBands = (eqBands: number[]) =>
    change({ eqBands, eqPreset: 255, eqEnabled: draft.eqEnabled === null ? null : true });
  const dirty = JSON.stringify(draft) !== JSON.stringify(held);
  const eqOff = draft.eqEnabled === false;
  const autoOff =
    draft.autoOffMinutes == null || AUTO_OFF.includes(draft.autoOffMinutes)
      ? AUTO_OFF
      : [...AUTO_OFF, draft.autoOffMinutes].sort((a, b) => a - b);
  const translated = <T extends number>(choices: readonly (readonly [T, string])[]) =>
    choices.map(([value, key]) => [value, t(key)] as const);

  const apply = async () => {
    setBusy(true);
    setMessage(null);
    try {
      const written = await setRazerHeadsetSettings(productId, draft);
      setHeld(written);
      setDraft(written);
      setMessage({ ok: true, text: t("headsetApplied") });
    } catch (error) {
      if (draft.eqPreset != null && draft.eqPreset !== held.eqPreset && String(error).includes("0x93")) {
        setRefused(new Set([...refused, draft.eqPreset]));
        setDraft({ ...draft, eqPreset: held.eqPreset });
        setMessage({ ok: false, text: t("headsetPresetRefused") });
      } else {
        setMessage({ ok: false, text: `${t("mouseFailed")} ${String(error)}` });
      }
    } finally {
      setBusy(false);
    }
  };

  const toggle = (key: keyof RazerHeadsetSettings, label: string, hint?: string, readOnly = false) =>
    typeof draft[key] === "boolean" ? (
      <label className="device-settings-toggle">
        <input
          type="checkbox"
          checked={draft[key] as boolean}
          disabled={readOnly}
          onChange={(event) => change({ [key]: event.target.checked })}
        />
        <span>
          {label}
          {hint ? <small>{hint}</small> : null}
        </span>
      </label>
    ) : null;

  return (
    <section className="device-settings-section mouse-settings">
      <h3>{t("headsetTitle")}</h3>

      {toggle("eqEnabled", t("headsetEq"), t("headsetEqHint"))}
      {draft.eqPreset != null ? (
        <>
          <ChoiceRow
            label={t("headsetEqPreset")}
            value={draft.eqPreset}
            choices={translated(EQ_PRESETS)}
            disabled={eqOff}
            refused={refused}
            onPick={(eqPreset) => change({ eqPreset })}
          />
          <ChoiceRow
            label={t("headsetEsports")}
            value={draft.eqPreset}
            choices={ESPORTS_PRESETS}
            disabled={eqOff}
            refused={refused}
            onPick={(eqPreset) => change({ eqPreset })}
          />
        </>
      ) : null}
      {draft.eqBands ? (
        <fieldset className={`eq-custom ${draft.eqPreset === 255 ? "is-active" : ""}`}>
          <legend>
            {t("headsetCustomEq")}
            <button
              type="button"
              className="eq-flat"
              onClick={() => tuneBands(draft.eqBands?.map(() => 0) ?? [])}
            >
              {t("headsetEqFlat")}
            </button>
          </legend>
          {draft.eqPreset !== 255 ? <p className="mouse-note">{t("headsetCustomEqHint")}</p> : null}
          <div className="eq-bands">
            {draft.eqBands.map((level, band) => (
              <label key={band} className="eq-band">
                <output>{level > 0 ? `+${level}` : level}</output>
                <input
                  type="range"
                  min={-5}
                  max={5}
                  step={1}
                  value={level}
                  aria-label={`${EQ_FREQS[band]} Hz`}
                  onChange={(event) =>
                    tuneBands(draft.eqBands?.map((v, i) => (i === band ? Number(event.target.value) : v)) ?? [])
                  }
                />
                <span>{EQ_FREQS[band]}</span>
              </label>
            ))}
          </div>
        </fieldset>
      ) : null}

      {draft.anc != null ? (
        <label className="mouse-slider">
          <span>{t("headsetAnc")}</span>
          <select value={draft.anc} onChange={(event) => change({ anc: Number(event.target.value) })}>
            <option value={0}>{t("off")}</option>
            {Array.from({ length: 10 }, (_, i) => i + 1).map((level) => (
              <option key={level} value={level}>
                {t("headsetAncLevel", { level })}
              </option>
            ))}
            <option value={255}>{t("headsetAncAmbient")}</option>
          </select>
        </label>
      ) : null}

      {toggle(
        "sidetone",
        t("headsetSidetone"),
        draft.sidetone && draft.micMuted ? t("headsetSidetoneMuted") : t("headsetSidetoneHint"),
      )}
      {draft.sidetoneLevel != null ? (
        <label className="mouse-slider">
          <span>{t("headsetSidetoneLevel")}</span>
          <input
            type="range"
            min={0}
            max={15}
            step={1}
            value={draft.sidetoneLevel}
            disabled={draft.sidetone === false}
            onChange={(event) => change({ sidetoneLevel: Number(event.target.value) })}
          />
          <output>{`${draft.sidetoneLevel}/15`}</output>
        </label>
      ) : null}

      {/* Razer headsets refuse a mute sent over USB; only their own button changes it. */}
      {toggle("micMuted", t("headsetMicMuted"), t("headsetMicMutedHint"), true)}
      {draft.micSensitivity != null ? (
        <label className="device-settings-row">
          <span>{t("headsetMicSensitivity")}</span>
          <select value={draft.micSensitivity} onChange={(event) => change({ micSensitivity: Number(event.target.value) })}>
            {MIC_SENSITIVITY.map((key, level) => (
              <option key={key} value={level}>
                {t(key)}
              </option>
            ))}
          </select>
        </label>
      ) : null}
      {draft.micPreset != null ? (
        <label className="device-settings-row">
          <span>{t("headsetMicPreset")}</span>
          <select value={draft.micPreset} onChange={(event) => change({ micPreset: Number(event.target.value) })}>
            {MIC_PRESETS.map(([value, key]) => (
              <option key={value} value={value}>
                {t(key)}
              </option>
            ))}
          </select>
        </label>
      ) : null}

      {toggle("doNotDisturb", t("headsetDoNotDisturb"), t("headsetDoNotDisturbHint"))}
      {draft.dongleLight != null ? (
        <label className="device-settings-toggle">
          <input
            type="checkbox"
            checked={draft.dongleLight !== 0}
            // The light's own mode is kept when it comes back on.
            onChange={(event) =>
              change({ dongleLight: event.target.checked ? held.dongleLight || 255 : 0 })
            }
          />
          <span>{t("headsetDongleLight")}</span>
        </label>
      ) : null}
      {draft.autoOffMinutes != null ? (
        <label className="device-settings-row">
          <span>{t("headsetAutoOff")}</span>
          <select value={draft.autoOffMinutes} onChange={(event) => change({ autoOffMinutes: Number(event.target.value) })}>
            {autoOff.map((minutes) => (
              <option key={minutes} value={minutes}>
                {minutes === 0 ? t("off") : t("headsetMinutes", { count: minutes })}
              </option>
            ))}
          </select>
        </label>
      ) : null}

      {message ? (
        <p className={`mouse-note ${message.ok ? "is-ok" : "is-error"}`} role="status">
          {message.text}
        </p>
      ) : null}
      <button type="button" className="mouse-apply" disabled={!dirty || busy} onClick={() => void apply()}>
        {busy ? t("mouseApplying") : t("mouseApply")}
      </button>
    </section>
  );
}

/** Where Windows sends the sound when this headset comes on. */
function AudioSection({ device }: { device: DeviceReading }) {
  const { t } = useTranslation();
  const { settings, update } = useSettings();
  const [outputs, setOutputs] = useState<AudioOutput[] | null>(null);
  const [matched, setMatched] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const key = device.historyKey ?? "";
  const name = device.model.trim() || device.product.trim();

  useEffect(() => {
    let cancelled = false;
    audioOutputs(name, device.brandLabel)
      .then((found) => {
        if (cancelled) return;
        setOutputs(found.outputs);
        setMatched(found.matched);
      })
      .catch((err) => {
        if (!cancelled) setError(String(err));
      });
    return () => {
      cancelled = true;
    };
  }, [name, device.brandLabel]);

  const chosen = settings.audioOverrides[key] ?? "";
  const fallback = settings.audioFallback;
  const automatic = outputs?.find((output) => output.id === matched)?.name;
  const pick = (id: string) => {
    const next = { ...settings.audioOverrides };
    if (id) next[key] = id;
    else delete next[key];
    void update({ audioOverrides: next });
  };

  return (
    <section className="device-settings-section">
      <h3>{t("audioTitle")}</h3>
      <label className="device-settings-toggle">
        <input
          type="checkbox"
          checked={settings.audioSwitch}
          onChange={(event) => void update({ audioSwitch: event.target.checked })}
        />
        <span>
          {t("audioSwitch")}
          <small>{t("audioSwitchHint")}</small>
        </span>
      </label>
      <label className="device-settings-row">
        <span>{t("audioOutput")}</span>
        <select value={chosen} onChange={(event) => pick(event.target.value)} disabled={!outputs}>
          <option value="">{automatic ? t("audioAutomatic", { name: automatic }) : t("audioNoMatch")}</option>
          {(outputs ?? []).map((output) => (
            <option key={output.id} value={output.id}>
              {output.name}
            </option>
          ))}
        </select>
      </label>
      <label className="device-settings-row">
        <span>{t("audioFallback")}</span>
        <select
          value={fallback?.id ?? ""}
          onChange={(event) => {
            const output = outputs?.find((o) => o.id === event.target.value);
            void update({ audioFallback: output ? { id: output.id, name: output.name } : null });
          }}
          disabled={!outputs}
        >
          <option value="">{t("audioFallbackPrevious")}</option>
          {fallback && !outputs?.some((o) => o.id === fallback.id) ? (
            <option value={fallback.id}>{t("audioFallbackOff", { name: fallback.name })}</option>
          ) : null}
          {(outputs ?? []).map((output) => (
            <option key={output.id} value={output.id}>
              {output.name}
            </option>
          ))}
        </select>
      </label>
      <p className="mouse-note">{t("audioFallbackHint")}</p>
      {error ? <p className="mouse-note is-error">{error}</p> : null}
    </section>
  );
}

/**
 * Everything a device lets Battery Hub set or tells it about itself, one
 * section per capability it answered: sensor settings for a mouse, its
 * firmware version, the audio output for a headset. Nothing is shown that
 * the device did not report.
 */
export function DeviceSettingsModal({ device, onClose }: DeviceSettingsModalProps) {
  const { t } = useTranslation();
  const found = device ? deviceCapabilities(device) : null;
  const shown = !!found && (found.mouse || found.firmware || found.audio);
  const panel = useDialog<HTMLDivElement>(shown, onClose);
  if (!device || !shown) return null;
  const name = device.model.trim() || device.product.trim() || device.brandLabel;

  return (
    <div
      className="fixed inset-0 z-50 flex items-end justify-center bg-black/60 backdrop-blur-sm sm:items-center"
      onClick={onClose}
    >
      <div
        className="theme-dialog max-h-[92vh] w-full max-w-sm overflow-y-auto rounded-2xl border border-white/10 bg-ink-900/95 p-5 shadow-2xl shadow-black/60"
        ref={panel}
        role="dialog"
        aria-modal="true"
        aria-labelledby="device-settings-title"
        tabIndex={-1}
        onClick={(event) => event.stopPropagation()}
      >
        <div className="mb-4 flex items-start justify-between gap-3">
          <div>
            <p className="text-[10px] font-semibold tracking-wide text-neutral-500 uppercase">
              {t("deviceSettings")}
            </p>
            <h2 id="device-settings-title" className="text-base font-semibold text-neutral-100">
              {name}
            </h2>
          </div>
          <button
            type="button"
            onClick={onClose}
            className="grid h-8 w-8 shrink-0 place-items-center rounded-lg text-neutral-400 transition hover:bg-white/10 hover:text-neutral-100"
            aria-label={t("close")}
          >
            ✕
          </button>
        </div>

        {found.mouse && device.mouseConfig ? <MouseSection key={device.mouseConfig.target} config={device.mouseConfig} /> : null}
        {found.firmware ? <FirmwareSection key={deviceIdentity(device)} device={device} name={name} /> : null}
        {found.audio && device.vendorId === RAZER_VID ? (
          <RazerHeadsetSection key={device.productId} productId={device.productId} />
        ) : null}
        {found.audio ? <AudioSection device={device} /> : null}
      </div>
    </div>
  );
}
