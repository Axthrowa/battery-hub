// Copyright (c) 2026 AxthrowA. All rights reserved.
import { useEffect, useState } from "react";
import type { CSSProperties } from "react";
import { useTranslation } from "react-i18next";
import { useDialog } from "../hooks/useDialog";
import { useSettings } from "../context/SettingsContext";
import { useBatteryHistory } from "../hooks/useBatteryHistory";
import { deviceRatedHours, exportCsv, levelNumber, longHistory, lowThresholdOf, systemSounds, type DeviceKind, type DeviceReading, type HistoryMonth } from "../lib/bridge";
import { formatRuntime, remainingEstimate } from "../lib/chargeStats";
import { levelRange } from "../lib/history";
import { levelColor } from "../lib/batteryLevel";
import { BatteryChart } from "./BatteryTrend";
import { CHART_STYLES } from "../i18n/resources";
import { TrustBadge } from "./TrustBadge";
import { chargeProgress } from "../lib/chargePhase";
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
  const [sounds, setSounds] = useState<string[]>([]);
  const [months, setMonths] = useState<HistoryMonth[]>([]);
  useEffect(() => {
    if (!key) return;
    void systemSounds().then((names) => setSounds(names ?? []));
    void longHistory(key).then((list) => setMonths(list ?? []));
  }, [key]);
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
  const sound = key ? settings.deviceSounds[key] ?? "" : "";
  const setSound = (value: string) => {
    if (!key) return;
    const next = { ...settings.deviceSounds };
    if (value) next[key] = value;
    else delete next[key];
    void update({ deviceSounds: next });
  };
  const muted = key ? settings.mutedDevices.includes(key) : false;
  const setMuted = (off: boolean) => {
    if (!key) return;
    const others = settings.mutedDevices.filter((entry) => entry !== key);
    void update({ mutedDevices: off ? [...others, key] : others });
  };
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

  const level = device.ok ? device.percent : null;
  const color = levelColor(level, device.ok);
  const stateLabel = !device.ok
    ? t("detected")
    : device.full
      ? t("statsFull")
      : device.charging
        ? t("statsCharging")
        : t("statsOnBattery");
  const label = (text: string) => text.replace(/[:：]\s*$/, "");
  const usedShare = consumed != null && consumed > 0 ? Math.min(100, consumed) : null;
  const rates = Object.entries(device.drainByRate ?? {})
    .map(([hz, [points, ms]]) => ({ hz: Number(hz), perHour: ms > 0 ? (points / ms) * 3_600_000 : 0, ms }))
    .filter((rate) => rate.ms >= 20 * 60_000 && rate.perHour > 0)
    .sort((a, b) => a.hz - b.hz);
  const fastest = rates.reduce((max, rate) => Math.max(max, rate.perHour), 0);
  const games = Object.entries(device.drainByGame ?? {})
    .map(([exe, [points, ms]]) => ({ exe: exe.replace(/\.exe$/i, ""), perHour: ms > 0 ? (points / ms) * 3_600_000 : 0, ms }))
    .filter((game) => game.ms >= 20 * 60_000 && game.perHour > 0)
    .sort((a, b) => b.perHour - a.perHour)
    .slice(0, 8);
  const hungriest = games.reduce((max, game) => Math.max(max, game.perHour), 0);
  const progress = device.ok && device.charging && !device.full ? chargeProgress(samples, level) : null;

  return (
    <div
      className="fixed inset-0 z-50 flex items-end justify-center bg-black/60 backdrop-blur-sm sm:items-center"
      onClick={onClose}
    >
      <div
        className="theme-dialog stats-dialog max-h-[92vh] w-full max-w-lg overflow-y-auto rounded-2xl border border-white/10 bg-ink-900/95 p-5 shadow-2xl shadow-black/60"
        ref={panel}
        role="dialog"
        aria-modal="true"
        aria-labelledby="charge-stats-title"
        tabIndex={-1}
        onClick={(event) => event.stopPropagation()}
        style={{ "--stats-color": color } as CSSProperties}
      >
        <header className="stats-head">
          <div className="stats-gauge" aria-hidden>
            <svg viewBox="0 0 64 64">
              <circle cx="32" cy="32" r="27" className="stats-gauge-track" />
              <circle
                cx="32"
                cy="32"
                r="27"
                className="stats-gauge-fill"
                strokeDasharray={`${((level ?? 0) / 100) * 169.6} 169.6`}
              />
            </svg>
            <span>{level != null ? levelNumber(device) : "—"}</span>
          </div>
          <div className="min-w-0 flex-1">
            <p className="stats-brand">
              {device.brandLabel} <TrustBadge trust={device.trust} />
            </p>
            <h2 id="charge-stats-title" className="stats-name">
              {name}
            </h2>
            <p className="stats-state">
              <span className="stats-dot" />
              {stateLabel}
              {progress ? (
                <span className="stats-left">
                  {progress.minutesToFull != null
                    ? t("statsFullIn", { time: duration(progress.minutesToFull * 60_000) })
                    : null}
                  <em>{progress.phase === "trickle" ? t("statsTrickle") : t("statsFast")}</em>
                </span>
              ) : null}
              {remaining != null && !device.charging ? (
                <span className="stats-left">
                  {t("statsLeft", { time: duration(remaining) })}
                  <em>{t("statsEstimated")}</em>
                </span>
              ) : null}
            </p>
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

        <section className="stats-card" aria-labelledby="battery-history-title">
          <div className="flex items-center justify-between gap-2">
            <h3 id="battery-history-title" className="stats-card-title">
              {t("historyTitle")}
            </h3>
            <div className="flex flex-wrap justify-end gap-1.5">
              <div className="stats-segment" role="group" aria-label={t("chartStyle")}>
                {CHART_STYLES.map((style) => (
                  <button
                    key={style}
                    type="button"
                    aria-pressed={settings.chartStyle === style}
                    onClick={() => void update({ chartStyle: style })}
                  >
                    {t(style === "line" ? "chartLine" : style === "area" ? "chartArea" : "chartBars")}
                  </button>
                ))}
              </div>
              <div className="stats-segment" role="group" aria-label={t("historyTitle")}>
                {([7, 30] as const).map((span) => (
                  <button key={span} type="button" aria-pressed={days === span} onClick={() => setDays(span)}>
                    {t("historyDays", { days: span })}
                  </button>
                ))}
              </div>
            </div>
          </div>
          {samples.length > 1 ? (
            <BatteryChart
              samples={samples}
              days={days}
              color={color}
              threshold={threshold}
              locale={locale}
              variant={settings.chartStyle}
              dayRangeLabel={(day, min, max) => t("chartDayRange", { day, min, max })}
              label={range ? t("trendLabel", { days, min: range[0], max: range[1] }) : t("historyTitle")}
            />
          ) : (
            <p className="my-3 text-xs text-neutral-500">{t("historyEmpty")}</p>
          )}
          {range ? <p className="stats-range">{t("trendLabel", { days, min: range[0], max: range[1] })}</p> : null}
        </section>

        {months.length > 0 ? (
          <section className="stats-card" aria-labelledby="long-history-title">
            <h3 id="long-history-title" className="stats-card-title">
              {t("longHistoryTitle")}
            </h3>
            <p className="mb-2 text-[11px] text-neutral-500">{t("longHistoryHint")}</p>
            <table className="stats-months">
              <thead>
                <tr>
                  <th scope="col">{t("longHistoryMonth")}</th>
                  <th scope="col">{t("longHistoryRange")}</th>
                  <th scope="col">{t("longHistoryHealth")}</th>
                </tr>
              </thead>
              <tbody>
                {months.slice(-24).reverse().map((month) => (
                  <tr key={month.month}>
                    <th scope="row">
                      {new Date(`${month.month}-01T12:00:00`).toLocaleDateString(intlLocale(locale), { month: "long", year: "numeric" })}
                    </th>
                    <td>
                      <span className="stats-month-range">
                        <span className="stats-month-track" aria-hidden>
                          <span
                            style={{
                              left: `${month.lowest}%`,
                              width: `${Math.max(2, month.highest - month.lowest)}%`,
                              background: `linear-gradient(90deg, ${levelColor(month.lowest, true)}, ${levelColor(month.highest, true)})`,
                            }}
                          />
                        </span>
                        <span className="stats-month-values">
                          {t("longHistoryRangeValue", { lowest: month.lowest, highest: month.highest })}
                        </span>
                      </span>
                    </td>
                    <td>
                      {month.health != null ? (
                        <span className="stats-month-health" data-tone={month.health >= 80 ? "good" : month.health >= 60 ? "fair" : "poor"}>
                          %{month.health}
                        </span>
                      ) : (
                        <span className="stats-month-none">{t("longHistoryNoHealth")}</span>
                      )}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </section>
        ) : null}

        <section className="stats-tiles" aria-label={t("statsThisCharge")}>
          <div className="stats-tile">
            <span className="stats-tile-label">{label(t("usedCharge"))}</span>
            <strong>{usedShare != null ? `%${usedShare}` : "—"}</strong>
            <span className="stats-bar" aria-hidden>
              <span style={{ width: `${usedShare ?? 0}%` }} />
            </span>
          </div>
          <div className="stats-tile">
            <span className="stats-tile-label">{label(t("currentRuntime"))}</span>
            <strong>{duration(elapsed)}</strong>
            <span className="stats-tile-sub">{label(t("fullAt"))} {whenLabel(device.fullChargedAtMs, locale)}</span>
          </div>
          <div className="stats-tile">
            <span className="stats-tile-label">{t("previousCycle")}</span>
            <strong>{previousElapsed != null && previousElapsed > 0 ? duration(previousElapsed) : "—"}</strong>
            <span className="stats-tile-sub">
              {previousConsumed != null && previousConsumed > 0 ? t("statsUsedPoints", { points: previousConsumed }) : " "}
            </span>
          </div>
          <div className="stats-tile">
            <span className="stats-tile-label">{t("hoursPerFullTitle")}</span>
            <strong>{device.hoursPerFull != null ? t("statsHours", { hours: Math.round(device.hoursPerFull) }) : "—"}</strong>
            <span className="stats-tile-sub">{rated != null ? t("ratedHours", { hours: rated }) : t("statsMeasured")}</span>
          </div>
          <div className="stats-tile is-wide">
            <span className="stats-tile-label">{t("healthTitle")}</span>
            {device.healthPercent != null ? (
              <>
                <strong>{t("healthCapacity", { percent: device.healthPercent })}</strong>
                <span className="stats-bar is-health" aria-hidden>
                  <span style={{ width: `${Math.min(100, device.healthPercent)}%` }} />
                </span>
                <span className="stats-tile-sub">
                  {device.healthFadeAtMs
                    ? t("healthFadeAt", {
                        date: new Date(device.healthFadeAtMs).toLocaleDateString(intlLocale(locale), { month: "long", year: "numeric" }),
                      })
                    : t("healthNoFade")}
                </span>
              </>
            ) : (
              <span className="stats-tile-sub">{t("healthNotYet")}</span>
            )}
          </div>
        </section>

        {rates.length ? (
          <section className="stats-card" aria-labelledby="drain-by-rate-title">
            <h3 id="drain-by-rate-title" className="stats-card-title">
              {t("statsDrainByRate")}
            </h3>
            <ul className="stats-rates">
              {rates.map((rate) => (
                <li key={rate.hz}>
                  <span className="stats-rate-hz">{rate.hz} Hz</span>
                  <span className="stats-bar" aria-hidden>
                    <span style={{ width: `${fastest ? (rate.perHour / fastest) * 100 : 0}%` }} />
                  </span>
                  <span className="stats-rate-value">{t("statsPerHour", { points: rate.perHour.toFixed(1) })}</span>
                </li>
              ))}
            </ul>
          </section>
        ) : null}

        {games.length ? (
          <section className="stats-card" aria-labelledby="drain-by-game-title">
            <h3 id="drain-by-game-title" className="stats-card-title">
              {t("statsDrainByGame")}
            </h3>
            <ul className="stats-rates is-games">
              {games.map((game) => (
                <li key={game.exe}>
                  <span className="stats-rate-hz" title={game.exe}>{game.exe}</span>
                  <span className="stats-bar" aria-hidden>
                    <span style={{ width: `${hungriest ? (game.perHour / hungriest) * 100 : 0}%` }} />
                  </span>
                  <span className="stats-rate-value">{t("statsPerHour", { points: game.perHour.toFixed(1) })}</span>
                </li>
              ))}
            </ul>
          </section>
        ) : null}

        <section className="stats-card stats-footer">
          <label className="mb-3 flex items-center justify-between gap-3 text-xs text-neutral-300">
            <span>
              <span className="block">{t("deviceAlertsLabel")}</span>
              <span className="block text-[11px] text-neutral-500">{t("deviceAlertsHint")}</span>
            </span>
            <input
              type="checkbox"
              role="switch"
              className="h-4 w-4 accent-[var(--color-accent)]"
              checked={!muted}
              disabled={!key}
              onChange={(event) => setMuted(!event.target.checked)}
            />
          </label>
          <label className="flex items-center justify-between gap-3 text-xs text-neutral-300">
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
              {THRESHOLD_CHOICES.map((choice) => (
                <option key={choice} value={choice}>
                  %{choice}
                </option>
              ))}
            </select>
          </label>
          <label className="mt-3 flex items-center justify-between gap-3 text-xs text-neutral-300">
            <span>
              <span className="block">{t("deviceSoundLabel")}</span>
              <span className="block text-[11px] text-neutral-500">{t("deviceSoundHint")}</span>
            </span>
            <select
              className="max-w-[50%] rounded-lg border border-white/10 bg-ink-800 px-2 py-1 text-neutral-100 outline-none focus:border-accent/60"
              value={sound}
              disabled={!key}
              onChange={(event) => setSound(event.target.value)}
            >
              <option value="">{t("deviceSoundDefault")}</option>
              <option value="silent">{t("deviceSoundSilent")}</option>
              {sounds.map((name) => (
                <option key={name} value={name}>
                  {name}
                </option>
              ))}
            </select>
          </label>
          <div className="mt-3 flex flex-wrap items-center gap-2">
            <button
              type="button"
              disabled={!key}
              onClick={() => void exportThis()}
              className="rounded-lg border border-white/10 px-2.5 py-1 text-xs text-neutral-300 transition hover:border-white/25 disabled:opacity-50"
            >
              {t("exportCsv")}
            </button>
            {exported ? (
              <p className={`text-xs ${exported.ok ? "text-emerald-400" : "text-red-400"}`} role="status">
                {exported.text}
              </p>
            ) : null}
          </div>
        </section>
      </div>
    </div>
  );
}
