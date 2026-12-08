// Copyright (c) 2026 AxthrowA. All rights reserved.
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { useDialog } from "../hooks/useDialog";
import { assistantRetry, assistantStatus, createDeviceReport, type DeviceReading, type Learning } from "../lib/bridge";
import { deviceIdentity } from "../lib/identity";

interface AssistantModalProps {
  open: boolean;
  onClose: () => void;
  devices: DeviceReading[];
}

/** How often the learner's progress is asked while the panel is open. */
const REFRESH_MS = 10_000;

type Tone = "good" | "warn" | "muted";

/** One line per device: what Battery Hub knows about its level, and why. */
function describe(
  device: DeviceReading,
  learning: Learning | undefined,
  t: (key: string, options?: Record<string, unknown>) => string,
): { state: string; detail: string; tone: Tone } {
  const doubts = (device.doubts ?? []).map((doubt) =>
    doubt === "jump" ? t("doubtJump") : doubt === "sourcesDisagree" ? t("doubtSourcesDisagree") : t("unverifiedHint"),
  );
  if (device.ok && device.percent != null) {
    const confidence = device.confidence ?? null;
    if (device.unverified) {
      return { state: t("assistantDoubtful", { confidence: confidence ?? 0 }), detail: doubts.join(" · "), tone: "warn" };
    }
    return {
      state: t("assistantReading", { percent: device.percent, confidence: confidence ?? "–" }),
      detail: doubts.join(" · "),
      tone: "good",
    };
  }
  if (learning?.stopped) return { state: t("assistantStopped"), detail: t("assistantStoppedHint"), tone: "warn" };
  if (learning && learning.watching > 0) {
    return {
      state: t("assistantLearning"),
      detail: t("assistantLearningDetail", {
        bytes: learning.watching,
        falls: Math.min(learning.falls, 2),
        charged: learning.charged ? "✓" : "–",
        hours: Math.min(learning.hoursWatched, learning.hoursNeeded).toFixed(1),
        needed: learning.hoursNeeded,
      }),
      tone: "muted",
    };
  }
  if (learning) return { state: t("assistantNoCandidate"), detail: t("assistantNoCandidateHint"), tone: "warn" };
  return { state: t("assistantUnreadable"), detail: t("assistantUnreadableHint"), tone: "muted" };
}

export function AssistantModal({ open, onClose, devices }: AssistantModalProps) {
  const { t } = useTranslation();
  const [learning, setLearning] = useState<Learning[]>([]);
  const [report, setReport] = useState<{ ok: boolean; text: string } | null>(null);
  const [busy, setBusy] = useState(false);

  const [asked, setAsked] = useState(0);

  useEffect(() => {
    if (!open) return;
    let alive = true;
    const ask = () => void assistantStatus().then((list) => alive && setLearning(list ?? []));
    ask();
    const timer = window.setInterval(ask, REFRESH_MS);
    return () => {
      alive = false;
      window.clearInterval(timer);
    };
  }, [open, asked]);
  useEffect(() => {
    if (!open) setReport(null);
  }, [open]);

  const panel = useDialog<HTMLDivElement>(open, onClose);
  if (!open) return null;

  const sendReport = async () => {
    setBusy(true);
    try {
      const path = await createDeviceReport();
      setReport({ ok: true, text: t("deviceReportSaved", { path }) });
    } catch (error) {
      setReport({ ok: false, text: String(error) });
    } finally {
      setBusy(false);
    }
  };

  const shown = devices.filter((device) => device.ok || device.present);
  return (
    <div
      className="fixed inset-0 z-50 flex items-end justify-center bg-black/60 backdrop-blur-sm sm:items-center"
      onClick={onClose}
    >
      <div
        className="theme-dialog flex max-h-[85vh] w-full max-w-lg flex-col rounded-2xl border border-white/10 bg-ink-900/95 p-5 shadow-2xl shadow-black/60"
        ref={panel}
        role="dialog"
        aria-modal="true"
        aria-labelledby="assistant-title"
        tabIndex={-1}
        onClick={(event) => event.stopPropagation()}
      >
        <div className="mb-1 flex items-start justify-between gap-3">
          <h2 id="assistant-title" className="text-base font-semibold text-neutral-100">
            {t("assistant")}
          </h2>
          <button
            type="button"
            onClick={onClose}
            className="grid h-8 w-8 shrink-0 place-items-center rounded-lg text-neutral-400 transition hover:bg-white/10 hover:text-neutral-100"
            aria-label={t("close")}
          >
            ✕
          </button>
        </div>
        <p className="mb-4 text-xs text-neutral-400">{t("assistantIntro")}</p>

        <ul className="assistant-list min-h-0 flex-1 overflow-y-auto">
          {shown.length === 0 ? <li className="text-sm text-neutral-400">{t("assistantEmpty")}</li> : null}
          {shown.map((device) => {
            const learnt = learning.find(
              (entry) => entry.vendorId === device.vendorId && entry.productId === device.productId,
            );
            const { state, detail, tone } = describe(device, learnt, t);
            const name = device.model.trim() || device.product.trim() || device.brandLabel;
            return (
              <li key={deviceIdentity(device) || name} className={`assistant-row is-${tone}`}>
                <div className="assistant-row-head">
                  <span className="assistant-name">
                    {device.brandLabel !== "Device" ? `${device.brandLabel} · ` : ""}
                    {name}
                  </span>
                  <span className="assistant-state">{state}</span>
                </div>
                {detail ? <p className="assistant-detail">{detail}</p> : null}
                {learnt?.stopped && !(device.ok && device.percent != null) ? (
                  <button
                    type="button"
                    className="assistant-report mt-2"
                    onClick={() =>
                      void assistantRetry(learnt.vendorId, learnt.productId).then(() => setAsked((n) => n + 1))
                    }
                  >
                    {t("assistantRetry")}
                  </button>
                ) : null}
              </li>
            );
          })}
        </ul>

        <div className="mt-4 flex items-center justify-between gap-3 border-t border-white/10 pt-3">
          <p className="text-xs text-neutral-400">{t("assistantReportHint")}</p>
          <button type="button" className="assistant-report" onClick={() => void sendReport()} disabled={busy}>
            {t("deviceReport")}
          </button>
        </div>
        {report ? (
          <p className={`mt-2 break-all text-xs ${report.ok ? "text-neutral-300" : "text-red-300"}`} role="status">
            {report.text}
          </p>
        ) : null}
      </div>
    </div>
  );
}
