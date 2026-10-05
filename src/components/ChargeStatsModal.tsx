// Copyright (c) 2026 AxthrowA. All rights reserved.
import { useTranslation } from "react-i18next";
import type { DeviceReading } from "../lib/bridge";
import { formatRuntime, remainingEstimate } from "../lib/chargeStats";

interface ChargeStatsModalProps {
  device: DeviceReading | null;
  locale: string;
  onClose: () => void;
}

function whenLabel(ms: number | null | undefined, locale: string) {
  if (ms == null || ms <= 0) return "—";
  return new Date(ms).toLocaleString(locale === "tr" ? "tr-TR" : "en-GB", {
    day: "numeric",
    month: "short",
    year: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  });
}

export function ChargeStatsModal({ device, locale, onClose }: ChargeStatsModalProps) {
  const { t } = useTranslation();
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

  return (
    <div
      className="fixed inset-0 z-50 flex items-end justify-center bg-black/60 backdrop-blur-sm sm:items-center"
      onClick={onClose}
    >
      <div
        className="theme-dialog w-full max-w-sm rounded-2xl border border-white/10 bg-ink-900/95 p-5 shadow-2xl shadow-black/60"
        role="dialog"
        aria-labelledby="charge-stats-title"
        onClick={(event) => event.stopPropagation()}
      >
        <header className="mb-4 flex items-start justify-between gap-3">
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
        </header>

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
            <dd>
              {remaining != null
                ? `${remaining.typical ? "≈ " : ""}${duration(remaining.ms)}${remaining.typical ? ` (${t("typicalEstimate")})` : ""}`
                : t("noEstimate")}
            </dd>
          </div>
        </dl>
      </div>
    </div>
  );
}
