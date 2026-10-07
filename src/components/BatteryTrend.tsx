// Copyright (c) 2026 AxthrowA. All rights reserved.
import { HOURLY_GAP_MS, hourly, trendRuns, type HistorySample } from "../lib/history";
import { intlLocale } from "../i18n/locales";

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

/** The detailed view: level over time with 0/50/100 lines, day ticks and the warning level. */
export function BatteryChart({
  samples,
  days,
  color,
  threshold,
  locale,
  label,
}: {
  samples: HistorySample[];
  days: number;
  color: string;
  threshold: number;
  locale: string;
  label: string;
}) {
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
      <g transform={`translate(${LEFT} 4)`}>
        {runs.map((run, index) => (
          <path
            key={index}
            d={run.d}
            fill="none"
            stroke={run.charging ? CHARGING_COLOR : color}
            strokeWidth={1.6}
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        ))}
      </g>
    </svg>
  );
}
