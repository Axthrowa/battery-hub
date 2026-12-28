// Copyright (c) 2026 AxthrowA. All rights reserved.
import { useId } from "react";
import { HOURLY_GAP_MS, hourly, trendRuns, type HistorySample } from "../lib/history";
import { intlLocale } from "../i18n/locales";
import type { ChartStyle } from "../i18n/resources";
import { levelColor } from "../lib/batteryLevel";

const DAY_MS = 86_400_000;
/** Blue for time on the cable: apart from every level colour (green, amber, red). */
const CHARGING_COLOR = "#38bdf8";

/** The last `days` days on a card: one line, no axes, a gap where nothing was read. */
export function BatterySparkline({
  samples,
  days,
  color,
  label,
}: {
  samples: HistorySample[];
  days: number;
  color: string;
  label: string;
}) {
  const now = Date.now();
  const runs = trendRuns(hourly(samples), now - days * DAY_MS, now, 120, 24, HOURLY_GAP_MS);
  if (!runs.length) return null;
  return (
    <svg className="battery-sparkline" viewBox="0 0 120 24" preserveAspectRatio="none" role="img" aria-label={label}>
      <title>{label}</title>
      {runs.map((run, index) => (
        <path
          key={index}
          d={run.d}
          fill="none"
          stroke={run.charging ? CHARGING_COLOR : color}
          strokeWidth={1.5}
          strokeLinecap="round"
          strokeLinejoin="round"
          vectorEffect="non-scaling-stroke"
        />
      ))}
    </svg>
  );
}

const W = 300;
const H = 120;
const LEFT = 26;
const BOTTOM = 16;
const PLOT_W = W - LEFT - 4;
const PLOT_H = H - BOTTOM - 4;

/** Lowest, highest and mean level of each day in the window; null for a day without readings. */
export function dailyRanges(samples: HistorySample[], from: number, days: number) {
  const out: ({ min: number; max: number; mean: number } | null)[] = Array.from({ length: days }, () => null);
  const sums = new Array<number>(days).fill(0);
  const counts = new Array<number>(days).fill(0);
  for (const [seconds, level] of samples) {
    const day = Math.floor((seconds * 1000 - from) / DAY_MS);
    if (day < 0 || day >= days) continue;
    const range = out[day];
    out[day] = range ? { ...range, min: Math.min(range.min, level), max: Math.max(range.max, level) } : { min: level, max: level, mean: level };
    sums[day] += level;
    counts[day] += 1;
  }
  return out.map((range, day) => (range ? { ...range, mean: Math.round(sums[day] / counts[day]) } : null));
}

/** The detailed view: level over time with 0/50/100 lines, day ticks and the warning level. */
export function BatteryChart({
  samples,
  days,
  color,
  threshold,
  locale,
  label,
  variant = "line",
  dayRangeLabel,
}: {
  samples: HistorySample[];
  days: number;
  color: string;
  threshold: number;
  locale: string;
  label: string;
  /** Line, line over a filled area, or one bar per day from its lowest to its highest level. */
  variant?: ChartStyle;
  /** The hover text of a day's bar. */
  dayRangeLabel?: (day: string, min: number, max: number) => string;
}) {
  const fill = useId();
  const now = Date.now();
  const from = now - days * DAY_MS;
  const runs = trendRuns(samples, from, now, PLOT_W, PLOT_H);
  const step = days <= 7 ? 1 : 5;
  const ticks = Array.from({ length: Math.floor(days / step) + 1 }, (_, i) => now - i * step * DAY_MS);
  const dayLabel = new Intl.DateTimeFormat(intlLocale(locale), { day: "numeric", month: "short" });
  const y = (percent: number) => 4 + PLOT_H - (percent / 100) * PLOT_H;
  return (
    <svg className="battery-chart" viewBox={`0 0 ${W} ${H}`} role="img" aria-label={label}>
      <title>{label}</title>
      {[0, 50, 100].map((level) => (
        <g key={level}>
          <line x1={LEFT} x2={W - 4} y1={y(level)} y2={y(level)} className="battery-chart-grid" />
          <text x={LEFT - 4} y={y(level) + 3} textAnchor="end" className="battery-chart-axis">
            {level}%
          </text>
        </g>
      ))}
      <line
        x1={LEFT}
        x2={W - 4}
        y1={y(threshold)}
        y2={y(threshold)}
        className="battery-chart-threshold"
      />
      {ticks.map((at) => {
        const x = LEFT + ((at - from) / (now - from)) * PLOT_W;
        return (
          <text key={at} x={x} y={H - 4} textAnchor={x > W - 30 ? "end" : "middle"} className="battery-chart-axis">
            {dayLabel.format(at)}
          </text>
        );
      })}
      {variant === "bars" ? (
        <g transform={`translate(${LEFT} 4)`}>
          {dailyRanges(samples, from, days).map((range, day) => {
            if (!range) return null;
            const slot = PLOT_W / days;
            const width = Math.max(2, slot * 0.62);
            const top = PLOT_H - (range.max / 100) * PLOT_H;
            const height = Math.max(2, ((range.max - range.min) / 100) * PLOT_H);
            const dayName = dayLabel.format(from + day * DAY_MS);
            return (
              <rect
                key={day}
                x={day * slot + (slot - width) / 2}
                y={top}
                width={width}
                height={height}
                rx={Math.min(3, width / 2)}
                fill={levelColor(range.mean, true)}
                fillOpacity={0.85}
              >
                <title>{dayRangeLabel ? dayRangeLabel(dayName, range.min, range.max) : `${dayName}: ${range.min}–${range.max}%`}</title>
              </rect>
            );
          })}
        </g>
      ) : (
        <g transform={`translate(${LEFT} 4)`}>
          {variant === "area" ? (
            <defs>
              <linearGradient id={fill} x1="0" x2="0" y1="0" y2="1">
                <stop offset="0%" stopColor={color} stopOpacity={0.34} />
                <stop offset="100%" stopColor={color} stopOpacity={0.02} />
              </linearGradient>
            </defs>
          ) : null}
          {variant === "area"
            ? runs.map((run, index) => (
                <path key={`a${index}`} d={`${run.d}L${run.x1.toFixed(1)} ${PLOT_H}L${run.x0.toFixed(1)} ${PLOT_H}Z`} fill={`url(#${fill})`} stroke="none" />
              ))
            : null}
          {runs.map((run, index) => (
            <path
              key={index}
              d={run.d}
              fill="none"
              stroke={run.charging ? CHARGING_COLOR : color}
              strokeWidth={variant === "area" ? 1.8 : 1.6}
              strokeLinecap="round"
              strokeLinejoin="round"
            />
          ))}
        </g>
      )}
    </svg>
  );
}
