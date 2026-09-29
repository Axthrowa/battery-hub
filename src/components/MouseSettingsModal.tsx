// Copyright (c) 2026 AxthrowA. All rights reserved.
import { useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { setMouseSetting } from "../lib/bridge";
import type { AnalogButton, AnalogChange, DeviceReading, MouseChange } from "../lib/bridge";
import { dpiBounds, snapDpi } from "../lib/mouseDpi";

interface MouseSettingsModalProps {
  device: DeviceReading | null;
  onClose: () => void;
}

export function MouseSettingsModal({ device, onClose }: MouseSettingsModalProps) {
  const { t } = useTranslation();
  const config = device?.mouseConfig;
  const [stage, setStage] = useState<number | null>(null);
  const [dpi, setDpi] = useState<number | null>(null);
  const [rate, setRate] = useState<number | null>(null);
  const [buttons, setButtons] = useState<AnalogButton[]>([]);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<{ ok: boolean; text: string } | null>(null);

  // Start from what the mouse holds whenever a different mouse is opened.
  const target = config?.target;
  useEffect(() => {
    setStage(config?.stage ?? null);
    setDpi(config?.dpi ?? null);
    setRate(config?.pollingHz ?? null);
    setButtons(config?.buttons ?? []);
    setMessage(null);
  }, [target]);

  const bounds = useMemo(() => (config ? dpiBounds(config.dpiRanges) : null), [config]);
  if (!device || !config) return null;

  const name = device.model.trim() || device.product.trim() || device.brandLabel;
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

  const apply = async () => {
    setBusy(true);
    setMessage(null);
    try {
      let updated = sensorDirty ? await setMouseSetting(config.target, change) : null;
      for (const button of buttonChanges) {
        updated = await setMouseSetting(config.target, { button });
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
    <div
      className="fixed inset-0 z-50 flex items-end justify-center bg-black/60 backdrop-blur-sm sm:items-center"
      onClick={onClose}
    >
      <div
        className="theme-dialog w-full max-w-sm rounded-2xl border border-white/10 bg-ink-900/95 p-5 shadow-2xl shadow-black/60"
        role="dialog"
        aria-labelledby="mouse-settings-title"
        onClick={(event) => event.stopPropagation()}
      >
        <header className="mb-4 flex items-start justify-between gap-3">
          <div>
            <p className="text-[10px] font-semibold tracking-wide text-neutral-500 uppercase">
              {t("mouseSettings")}
            </p>
            <h2 id="mouse-settings-title" className="text-base font-semibold text-neutral-100">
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
        </header>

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
          {config.volatile ? <p className="mouse-note">{t("mouseVolatile")}</p> : null}
          {message ? (
            <p className={`mouse-note ${message.ok ? "is-ok" : "is-error"}`} role="status">
              {message.text}
            </p>
          ) : null}

          <button
            type="button"
            className="mouse-apply"
            disabled={!dirty || busy}
            onClick={() => void apply()}
          >
            {busy ? t("mouseApplying") : t("mouseApply")}
          </button>
        </div>
      </div>
    </div>
  );
}
