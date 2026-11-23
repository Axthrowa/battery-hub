// Copyright (c) 2026 AxthrowA. All rights reserved.
import type { ReactNode } from "react";
import { useId } from "react";

// Building blocks shared by the settings tabs.
export function Section({ title, hint, children }: { title: string; hint?: string; children: ReactNode }) {
  return (
    <section className="settings-section mb-5">
      <p className="settings-section-title mb-1 text-xs font-medium tracking-wide text-neutral-400 uppercase">{title}</p>
      {hint ? <p className="settings-section-hint mb-2 text-xs text-neutral-500">{hint}</p> : <div className="mb-2" />}
      {children}
    </section>
  );
}

export function Choice({
  active,
  onClick,
  children,
}: {
  active: boolean;
  onClick: () => void;
  children: ReactNode;
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      aria-pressed={active}
      className={`settings-choice rounded-xl border px-3 py-2.5 text-sm transition ${
        active
          ? "border-accent/60 bg-accent/15 text-accent"
          : "border-white/10 bg-ink-800 text-neutral-300 hover:border-white/25"
      }`}
    >
      {children}
    </button>
  );
}

/** One chosen-file row: what is in force, and the buttons that change it. */
export function PickRow({
  label,
  hint,
  current,
  fallback,
  error,
  onChoose,
  onClear,
  onTest,
  chooseLabel,
  clearLabel,
  testLabel,
}: {
  label: string;
  hint?: string;
  current: string | null;
  fallback: string;
  error?: string | null;
  onChoose: () => void;
  onClear: () => void;
  onTest?: () => void;
  chooseLabel: string;
  clearLabel: string;
  testLabel: string;
}) {
  return (
    <div className="settings-pick mt-2 rounded-xl border border-white/10 bg-ink-800 p-3.5">
      <p className="text-sm text-neutral-200">{label}</p>
      {hint ? <p className="mt-0.5 text-xs text-neutral-500">{hint}</p> : null}
      <p className="mt-1.5 truncate text-xs text-neutral-400">{current ?? fallback}</p>
      {error ? <p className="mt-1 text-xs text-red-300">{error}</p> : null}
      <div className="mt-2.5 flex gap-2">
        <button
          type="button"
          onClick={onChoose}
          className="flex-1 rounded-lg border border-white/10 py-1.5 text-xs text-neutral-300 transition hover:border-white/25"
        >
          {chooseLabel}
        </button>
        {current ? (
          <button
            type="button"
            onClick={onClear}
            className="flex-1 rounded-lg border border-white/10 py-1.5 text-xs text-neutral-300 transition hover:border-white/25"
          >
            {clearLabel}
          </button>
        ) : null}
        {onTest ? (
          <button
            type="button"
            onClick={onTest}
            className="flex-1 rounded-lg border border-accent/40 py-1.5 text-xs text-accent transition hover:border-accent/70"
          >
            {testLabel}
          </button>
        ) : null}
      </div>
    </div>
  );
}

export function Toggle({
  label,
  hint,
  checked,
  onChange,
}: {
  label: string;
  hint: string;
  checked: boolean;
  onChange: (value: boolean) => void;
}) {
  const id = useId();
  return (
    <label className="settings-toggle flex cursor-pointer items-center justify-between gap-3 rounded-xl border border-white/10 bg-ink-800 p-3.5">
      <span>
        <span id={`${id}-label`} className="block text-sm text-neutral-200">{label}</span>
        <span id={`${id}-hint`} className="block text-xs text-neutral-500">{hint}</span>
      </span>
      <span className="relative inline-flex shrink-0">
        <input
          type="checkbox"
          role="switch"
          aria-labelledby={`${id}-label`}
          aria-describedby={`${id}-hint`}
          className="peer sr-only"
          checked={checked}
          onChange={(event) => onChange(event.target.checked)}
        />
        <span className="h-6 w-11 rounded-full bg-ink-700 transition peer-checked:bg-accent/70" />
        <span className="knob absolute top-0.5 left-0.5 h-5 w-5 rounded-full bg-neutral-300 transition peer-checked:translate-x-5" />
      </span>
    </label>
  );
}

/** A Windows sound for one alert, played when no file of the user's is chosen. */
export function SystemSoundSelect({
  label,
  value,
  options,
  defaultLabel,
  onChange,
}: {
  label: string;
  value: string | null;
  options: string[];
  defaultLabel: string;
  onChange: (value: string | null) => void;
}) {
  return (
    <label className="mt-1.5 flex items-center justify-between gap-3 rounded-xl border border-white/5 bg-ink-800/60 px-3 py-2 text-xs text-neutral-300">
      <span>{label}</span>
      <select
        className="max-w-[60%] rounded-lg border border-white/10 bg-ink-900 px-2 py-1 text-neutral-100 outline-none focus:border-accent/60"
        value={value ?? ""}
        onChange={(event) => onChange(event.target.value || null)}
      >
        <option value="">{defaultLabel}</option>
        {options.map((name) => (
          <option key={name} value={name}>
            {name}
          </option>
        ))}
      </select>
    </label>
  );
}

export const FIELD =
  "rounded-lg border border-white/10 bg-ink-900 px-2 py-1 text-neutral-100 outline-none focus:border-accent/60";
