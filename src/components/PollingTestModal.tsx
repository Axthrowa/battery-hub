// Copyright (c) 2026 AxthrowA. All rights reserved.
import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { useDialog } from "../hooks/useDialog";
import { keyboardRate, mouseRate, nearestStandard } from "../lib/pollingRate";

interface PollingTestModalProps {
  open: boolean;
  onClose: () => void;
}

type Mode = "mouse" | "keyboard";

/** How much history the live figure is taken from. */
const WINDOW_MS = 1000;

export function PollingTestModal({ open, onClose }: PollingTestModalProps) {
  const { t } = useTranslation();
  const [mode, setMode] = useState<Mode>("mouse");
  const [live, setLive] = useState<number | null>(null);
  const [peak, setPeak] = useState<number | null>(null);
  const [samples, setSamples] = useState(0);
  const area = useRef<HTMLDivElement>(null);
  const stamps = useRef<number[]>([]);
  const keyGaps = useRef<number[]>([]);
  const lastKey = useRef<{ code: string; at: number } | null>(null);

  const reset = useCallback(() => {
    stamps.current = [];
    keyGaps.current = [];
    lastKey.current = null;
    setLive(null);
    setPeak(null);
    setSamples(0);
  }, []);

  useEffect(() => {
    if (open) reset();
  }, [open, mode, reset]);

  // Mouse: every raw report, with its own timestamp. `pointerrawupdate`
  // arrives at the device's rate; `pointermove` with its coalesced events is
  // the fallback where it is not offered.
  useEffect(() => {
    const element = area.current;
    if (!open || mode !== "mouse" || !element) return;
    const raw = "onpointerrawupdate" in window;
    const record = (event: Event) => {
      const pointer = event as PointerEvent;
      if (pointer.pointerType !== "mouse") return;
      const batch = !raw && pointer.getCoalescedEvents ? pointer.getCoalescedEvents() : [pointer];
      for (const sample of batch.length ? batch : [pointer]) stamps.current.push(sample.timeStamp);
    };
    const type = raw ? "pointerrawupdate" : "pointermove";
    element.addEventListener(type, record);
    return () => element.removeEventListener(type, record);
  }, [open, mode]);

  // Keyboard: the gap between two different keys going down.
  useEffect(() => {
    if (!open || mode !== "keyboard") return;
    const onKey = (event: KeyboardEvent) => {
      // These work the dialog itself: without them the keyboard could not leave it.
      if (event.repeat || ["Escape", "Tab", "Enter"].includes(event.key)) return;
      event.preventDefault();
      const previous = lastKey.current;
      if (previous && previous.code !== event.code) keyGaps.current.push(event.timeStamp - previous.at);
      lastKey.current = { code: event.code, at: event.timeStamp };
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [open, mode]);

  useEffect(() => {
    if (!open) return;
    const timer = window.setInterval(() => {
      if (mode === "mouse") {
        const now = performance.now();
        stamps.current = stamps.current.filter((stamp) => now - stamp < WINDOW_MS * 5);
        const recent = stamps.current.filter((stamp) => now - stamp < WINDOW_MS);
        const rate = mouseRate(recent);
        setSamples(recent.length);
        if (rate !== null) {
          setLive(rate);
          setPeak((best) => (best === null || rate > best ? rate : best));
        }
      } else {
        const rate = keyboardRate(keyGaps.current);
        setSamples(keyGaps.current.length);
        setLive(rate);
        setPeak(rate);
      }
    }, 150);
    return () => window.clearInterval(timer);
  }, [open, mode]);

  const panel = useDialog<HTMLDivElement>(open, onClose);
  if (!open) return null;

  const shown = live;
  return (
    <div
      className="fixed inset-0 z-50 flex items-end justify-center bg-black/60 backdrop-blur-sm sm:items-center"
      onClick={onClose}
    >
      <div
        className="theme-dialog w-full max-w-md rounded-2xl border border-white/10 bg-ink-900/95 p-5 shadow-2xl shadow-black/60"
        ref={panel}
        role="dialog"
        aria-modal="true"
        aria-labelledby="polling-test-title"
        tabIndex={-1}
        onClick={(event) => event.stopPropagation()}
      >
        <div className="mb-4 flex items-start justify-between gap-3">
          <h2 id="polling-test-title" className="text-base font-semibold text-neutral-100">
            {t("pollingTest")}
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

        <div className="mouse-choice-row mb-3" role="tablist">
          {(["mouse", "keyboard"] as const).map((item) => (
            <button
              key={item}
              type="button"
              role="tab"
              aria-selected={mode === item}
              className={mode === item ? "is-active" : undefined}
              onClick={() => setMode(item)}
            >
              {item === "mouse" ? t("pollingMouse") : t("pollingKeyboard")}
            </button>
          ))}
        </div>

        {mode === "mouse" ? (
          <div ref={area} className="polling-area" aria-label={t("pollingMouseHint")}>
            <span>{t("pollingMouseHint")}</span>
          </div>
        ) : (
          <div className="polling-area is-keyboard">
            <span>{t("pollingKeyboardHint")}</span>
          </div>
        )}

        <dl className="polling-results">
          <div>
            <dt>{mode === "mouse" ? t("pollingLive") : t("pollingEstimate")}</dt>
            <dd>{live !== null ? `${Math.round(live)} Hz` : "—"}</dd>
          </div>
          <div>
            <dt>{mode === "mouse" ? t("pollingPeak") : t("pollingSamples")}</dt>
            <dd>{mode === "mouse" ? (peak !== null ? `${Math.round(peak)} Hz` : "—") : samples}</dd>
          </div>
          <div>
            <dt>{t("pollingNearest")}</dt>
            <dd>{shown !== null ? `${nearestStandard(shown)} Hz` : "—"}</dd>
          </div>
        </dl>

        <p className="mouse-note mt-3">{mode === "mouse" ? t("pollingMouseNote") : t("pollingKeyboardNote")}</p>
        <button type="button" className="mouse-apply mt-3 w-full" onClick={reset}>
          {t("pollingReset")}
        </button>
      </div>
    </div>
  );
}
