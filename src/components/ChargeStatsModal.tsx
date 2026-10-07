// Copyright (c) 2026 AxthrowA. All rights reserved.
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { useDialog } from "../hooks/useDialog";
import { useSettings } from "../context/SettingsContext";
import { useBatteryHistory } from "../hooks/useBatteryHistory";
import { deviceRatedHours, exportCsv, lowThresholdOf, type DeviceKind, type DeviceReading } from "../lib/bridge";
import { formatRuntime, remainingEstimate } from "../lib/chargeStats";
import { levelRange } from "../lib/history";
import { levelColor } from "./BatteryRing";
import { BatteryChart } from "./BatteryTrend";
import { intlLocale } from "../i18n/locales";

interface ChargeStatsModalProps {
  device: DeviceReading | null;
  locale: string;
  onClose: () => void;
}

/** Mirrors `notify::default_low_threshold` in the tray, for the "Default" option. */
const KIND_LOW_DEFAULT: Record<DeviceKind, number> = {
  mouse: 20,
  keyboard: 15,
  headset: 10,
  speaker: 10,
  gamepad: 15,
  device: 20,
};
const THRESHOLD_CHOICES = [5, 10, 15, 20, 25, 30, 40, 50];

function whenLabel(ms: number | null | undefined, locale: string) {
  if (ms == null || ms <= 0) return "—";
  return new Date(ms).toLocaleString(intlLocale(locale), {
    day: "numeric",
    month: "short",
    year: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  });
}

export function ChargeStatsModal({ device, locale, onClose }: ChargeStatsModalProps) {
  const { t } = useTranslation();
  const { settings, update } = useSettings();
  const [days, setDays] = useState<7 | 30>(7);
  const [rated, setRated] = useState<number | null>(null);
  const [exported, setExported] = useState<{ ok: boolean; text: string } | null>(null);
  const key = device?.historyKey ?? null;
  const history = useBatteryHistory(key ? [key] : [], days);
  const brand = device?.brandLabel ?? "";
  const model = (device?.model || device?.product || "").trim();

  useEffect(() => {
    setRated(null);
    setExported(null);
    if (!brand || model.length < 3) return;
    let cancelled = false;
    void deviceRatedHours(brand, model).then((hours) => {
      if (!cancelled) setRated(hours ?? null);
    });
    return () => {
      cancelled = true;
    };
  }, [brand, model]);

  const panel = useDialog<HTMLDivElement>(!!device, onClose);
  if (!device) return null;

  const name = device.model.trim() || device.product.trim() || device.brandLabel;
  const elapsed = device.batteryRuntimeMs ?? null;
  const consumed = device.consumedPercent ?? null;
  const previousElapsed = device.previousBatteryRuntimeMs ?? null;
  const previousConsumed = device.previousConsumedPercent ?? null;
  const remaining = remainingEstimate(device);
  const duration = (ms: number | null) =>
    ms != null && ms > 0
      ? formatRuntime(ms, t("dayShort"), t("hourShort"), t("minuteShort"))
      : "—";
  const samples = key ? history[key] ?? [] : [];
  const range = levelRange(samples, Date.now() - days * 86_400_000);
  const own = key ? settings.deviceThresholds[key] : undefined;
  const kindDefault = KIND_LOW_DEFAULT[device.kind] ?? 20;
  const threshold = own ?? lowThresholdOf(device);

  const setThreshold = (value: string) => {
    if (!key) return;
    const next = { ...settings.deviceThresholds };
    if (value === "default") delete next[key];
    else next[key] = Number(value);
    void update({ deviceThresholds: next });
  };

  const exportThis = async () => {
    setExported(null);
    try {
      const paths = await exportCsv(key ?? undefined);
      setExported({ ok: true, text: t("exportCsvDone", { path: paths[0] ?? "" }) });
    } catch (error) {
      setExported({ ok: false, text: String(error) });
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-end justify-center bg-black/60 backdrop-blur-sm sm:items-center"
      onClick={onClose}
    >
      <div
        className="theme-dialog max-h-[92vh] w-full max-w-md overflow-y-auto rounded-2xl border border-white/10 bg-ink-900/95 p-5 shadow-2xl shadow-black/60"
        ref={panel}
        role="dialog"
        aria-modal="true"
        aria-labelledby="charge-stats-title"
        tabIndex={-1}
        onClick={(event) => event.stopPropagation()}
      >
        <div className="mb-4 flex items-start justify-between gap-3">
          <div>
            <p className="text-[10px] font-semibold tracking-wide text-neutral-500 uppercase">
              {device.brandLabel}
            </p>
            <h2 id="charge-stats-title" className="text-base font-semibold text-neutral-100">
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

        <section aria-labelledby="battery-history-title">
          <div className="flex items-center justify-between gap-2">
            <h3 id="battery-history-title" className="text-xs font-semibold text-neutral-300">
              {t("historyTitle")}
            </h3>
            <div className="flex gap-1" role="group" aria-label={t("historyTitle")}>
              {([7, 30] as const).map((span) => (
                <button
                  key={span}
                  type="button"
                  aria-pressed={days === span}
                  onClick={() => setDays(span)}
                  className={`rounded-md border px-2 py-0.5 text-[11px] transition ${
                    days === span ? "border-accent/60 text-accent" : "border-white/10 text-neutral-400 hover:border-white/25"
                  }`}
                >
                  {t("historyDays", { days: span })}
                </button>
              ))}
            </div>
          </div>
          {samples.length > 1 ? (
            <BatteryChart
              samples={samples}
              days={days}
              color={levelColor(device.percent, true)}
              threshold={threshold}
              locale={locale}
              label={range ? t("trendLabel", { days, min: range[0], max: range[1] }) : t("historyTitle")}
            />
          ) : (
            <p className="my-3 text-xs text-neutral-500">{t("historyEmpty")}</p>
          )}
        </section>

        <dl className="charge-stats">
          <div>
            <dt>{t("fullAt")}</dt>
            <dd>{whenLabel(device.fullChargedAtMs, locale)}</dd>
          </div>
          <div>
            <dt>{t("usedCharge")}</dt>
            <dd>{consumed != null && consumed > 0 ? `${consumed}%` : "—"}</dd>
          </div>
          <div>
            <dt>{t("currentRuntime")}</dt>
            <dd>{duration(elapsed)}</dd>
          </div>
          <div>
            <dt>{t("previousCycle")}</dt>
            <dd>
              {previousElapsed != null && previousElapsed > 0
                ? `${duration(previousElapsed)}${previousConsumed != null && previousConsumed > 0 ? ` · ${previousConsumed}%` : ""}`
                : "—"}
            </dd>
          </div>
          <div>
            <dt>{t("remainingEstimate")}</dt>
            <dd>{remaining != null ? `≈ ${duration(remaining)}` : t("noEstimate")}</dd>
          </div>
          <div>
            <dt>{t("healthTitle")}</dt>
            <dd>
              {device.healthPercent != null
                ? t("healthCapacity", { percent: device.healthPercent })
                : t("healthNotYet")}
            </dd>
          </div>
          <div>
            <dt>{t("hoursPerFullTitle")}</dt>
            <dd>
              {device.hoursPerFull != null ? t("hoursPerFull", { hours: Math.round(device.hoursPerFull) }) : "—"}
              {rated != null ? ` · ${t("ratedHours", { hours: rated })}` : ""}
            </dd>
          </div>
        </dl>

        <label className="mt-4 flex items-center justify-between gap-3 text-xs text-neutral-300">
          <span>
            <span className="block">{t("lowThresholdLabel")}</span>
            <span className="block text-[11px] text-neutral-500">{t("lowThresholdHint")}</span>
          </span>
          <select
            className="rounded-lg border border-white/10 bg-ink-800 px-2 py-1 text-neutral-100 outline-none focus:border-accent/60"
            value={own != null ? String(own) : "default"}
            disabled={!key}
            onChange={(event) => setThreshold(event.target.value)}
          >
            <option value="default">{t("lowThresholdDefault", { level: kindDefault })}</option>
            {THRESHOLD_CHOICES.map((level) => (
              <option key={level} value={level}>
                %{level}
              </option>
            ))}
          </select>
        </label>

        <div className="mt-4 flex flex-col gap-1.5">
          <button
            type="button"
            disabled={!key}
            onClick={() => void exportThis()}
            className="self-start rounded-lg border border-white/10 px-2.5 py-1 text-xs text-neutral-300 transition hover:border-white/25 disabled:opacity-50"
          >
            {t("exportCsv")}
          </button>
          {exported ? (
            <p className={`text-xs ${exported.ok ? "text-emerald-400" : "text-red-400"}`} role="status">
              {exported.text}
            </p>
          ) : null}
        </div>
      </div>
    </div>
  );
}
