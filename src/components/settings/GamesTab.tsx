// Copyright (c) 2026 AxthrowA. All rights reserved.
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { useSettings } from "../../context/SettingsContext";
import { forgetDetectedGame } from "../../lib/bridge";
import { DPI_MAX, DPI_MIN, MAX_IGNORED, MAX_RULES, RATE_CHOICES, dpiOrNull, validExe, withIgnored, withRule } from "../../lib/gameProfile";
import { STANDARD_RATES } from "../../lib/pollingRate";
import type { GameProfiles, GameRule } from "../../lib/gameProfile";
import { useGameStatus } from "../../hooks/useGameStatus";

import { FIELD, Section, Toggle } from "./controls";

/** A DPI box: empty means "leave the mouse's own". Saved on blur or Enter. */
function DpiField({ value, onChange, label }: { value: number | null; onChange: (dpi: number | null) => void; label: string }) {
  const { t } = useTranslation();
  const [draft, setDraft] = useState(value == null ? "" : String(value));
  useEffect(() => setDraft(value == null ? "" : String(value)), [value]);
  const commit = () => {
    const next = draft.trim() === "" ? null : dpiOrNull(Number(draft));
    setDraft(next == null ? "" : String(next));
    if (next !== value) onChange(next);
  };
  return (
    <input
      type="number"
      min={DPI_MIN}
      max={DPI_MAX}
      step={50}
      inputMode="numeric"
      aria-label={label}
      title={label}
      placeholder={t("gameDpiKeep")}
      className={`${FIELD} w-20 text-right tabular-nums`}
      value={draft}
      onChange={(event) => setDraft(event.target.value)}
      onBlur={commit}
      onKeyDown={(event) => {
        if (event.key === "Enter") commit();
      }}
    />
  );
}

function RateSelect({
  value,
  onChange,
  label,
  choices,
  keepLabel,
}: {
  value: number | null;
  onChange: (hz: number | null) => void;
  label: string;
  choices: readonly number[];
  keepLabel?: string;
}) {
  return (
    <select
      aria-label={label}
      title={label}
      className={FIELD}
      value={value ?? ""}
      onChange={(event) => onChange(event.target.value ? Number(event.target.value) : null)}
    >
      {keepLabel ? <option value="">{keepLabel}</option> : null}
      {choices.map((hz) => (
        <option key={hz} value={hz}>
          {hz} Hz
        </option>
      ))}
    </select>
  );
}

const ROW = "flex flex-wrap items-center gap-2 rounded-xl border border-white/5 bg-ink-800/60 px-3 py-2 text-xs text-neutral-300";

/** Settings → Games: rate and DPI per game, the desktop settings to go back
 *  to, and the games found on their own. */
export function GamesTab() {
  const { t } = useTranslation();
  const { settings, update } = useSettings();
  const status = useGameStatus();
  const profiles = settings.gameProfiles;
  const [draft, setDraft] = useState("");
  const [problem, setProblem] = useState<string | null>(null);

  const save = (next: GameProfiles) => void update({ gameProfiles: next });
  const patch = (index: number, change: Partial<GameRule>) =>
    save({ ...profiles, rules: profiles.rules.map((rule, at) => (at === index ? { ...rule, ...change } : rule)) });
  const remove = (index: number) => {
    setProblem(null);
    save({ ...profiles, rules: profiles.rules.filter((_, at) => at !== index) });
  };
  /** Whether a list has room for one more; says so when it has not. */
  const room = (list: unknown[], max: number) => {
    setProblem(list.length < max ? null : t("gameListFull", { max }));
    return list.length < max;
  };
  const add = (exe: string) => {
    const name = exe.trim();
    if (!validExe(name)) {
      setProblem(t("gameExeInvalid"));
      return;
    }
    if (!listed(name) && !room(profiles.rules, MAX_RULES)) return;
    setProblem(null);
    setDraft("");
    save(withRule(profiles, name));
  };
  const listed = (exe: string) => profiles.rules.some((rule) => rule.exe.toLowerCase() === exe.toLowerCase());
  const ignored = (exe: string) => profiles.ignored.some((e) => e.toLowerCase() === exe.toLowerCase());
  const detected = status.detected.filter((exe) => !listed(exe) && !ignored(exe));
  const front = status.lastForeground;
  const offerFront = front && validExe(front) && !listed(front);

  return (
    <Section title={t("gameProfiles")} hint={t("gameProfilesHint")}>
      <Toggle
        label={t("gameProfilesEnable")}
        hint={t("gameProfilesEnableHint")}
        checked={profiles.enabled}
        onChange={(value) => save({ ...profiles, enabled: value })}
      />

      <p className="mt-4 mb-1 text-xs text-neutral-400">{t("gameDesktopSettings")}</p>
      <div className={ROW}>
        <span className="min-w-0 flex-1">
          <span className="block text-neutral-200">{t("gameDesktopRate")}</span>
          <span className="block text-[11px] text-neutral-500">{t("gameDesktopHint")}</span>
        </span>
        <RateSelect
          label={t("gameRate")}
          value={profiles.desktopRateHz}
          choices={STANDARD_RATES}
          keepLabel={t("gameDesktopRestore")}
          onChange={(hz) => save({ ...profiles, desktopRateHz: hz })}
        />
        <DpiField label={t("gameDpi")} value={profiles.desktopDpi} onChange={(dpi) => save({ ...profiles, desktopDpi: dpi })} />
      </div>

      <div className="mt-4">
        <Toggle
          label={t("gameAutoDetect")}
          hint={t("gameAutoDetectHint")}
          checked={profiles.autoDetect}
          onChange={(value) => save({ ...profiles, autoDetect: value })}
        />
      </div>
      {profiles.autoDetect ? (
        <>
          <div className={`${ROW} mt-2`}>
            <span className="min-w-0 flex-1 text-neutral-200">{t("gameAutoProfile")}</span>
            <RateSelect
              label={t("gameRate")}
              value={profiles.autoRateHz}
              choices={RATE_CHOICES}
              onChange={(hz) => save({ ...profiles, autoRateHz: hz ?? 4000 })}
            />
            <DpiField label={t("gameDpi")} value={profiles.autoDpi} onChange={(dpi) => save({ ...profiles, autoDpi: dpi })} />
          </div>
          {detected.length ? (
            <>
              <p className="mt-3 mb-1 text-xs text-neutral-400">{t("gameDetected")}</p>
              <ul className="flex flex-col gap-1.5">
                {detected.map((exe) => (
                  <li key={exe} className={ROW}>
                    <span className="min-w-0 flex-1 truncate font-mono text-[11px] text-neutral-200">{exe}</span>
                    <button
                      type="button"
                      onClick={() => {
                        if (room(profiles.rules, MAX_RULES)) save(withRule(profiles, exe, true));
                      }}
                      className="rounded-lg border border-accent/40 px-2 py-0.5 text-xs text-accent transition hover:border-accent"
                    >
                      {t("gameCustomize")}
                    </button>
                    <button
                      type="button"
                      onClick={() => {
                        if (!room(profiles.ignored, MAX_IGNORED)) return;
                        save(withIgnored(profiles, exe));
                        void forgetDetectedGame(exe);
                      }}
                      className="rounded-lg border border-white/10 px-2 py-0.5 text-xs transition hover:border-white/25"
                    >
                      {t("gameNotAGame")}
                    </button>
                  </li>
                ))}
              </ul>
            </>
          ) : null}
        </>
      ) : null}

      <p className="mt-4 mb-1 text-xs text-neutral-400">{t("gameRules")}</p>
      <div className="game-rule-head" aria-hidden>
        <span>{t("gameRate")}</span>
        <span>{t("gameDpi")}</span>
        <span>{t("gameMatchMinutes")}</span>
        <span />
      </div>
      <ul className="game-rules flex flex-col gap-1.5">
        {profiles.rules.map((rule, index) => (
          <li key={rule.exe} className={`${ROW} game-rule`}>
            <span className="min-w-0">
              <span className="block truncate text-neutral-200">{rule.label}</span>
              <span className="block truncate font-mono text-[11px] text-neutral-500">{rule.exe}</span>
            </span>
            <RateSelect
              label={`${rule.label} — ${t("gameRate")}`}
              value={rule.rateHz}
              choices={RATE_CHOICES}
              onChange={(hz) => patch(index, { rateHz: hz ?? 4000 })}
            />
            <DpiField label={`${rule.label} — ${t("gameDpi")}`} value={rule.dpi} onChange={(dpi) => patch(index, { dpi })} />
            <input
              type="number"
              min={1}
              max={240}
              inputMode="numeric"
              aria-label={`${rule.label} — ${t("gameMatchMinutes")}`}
              title={t("gameMatchMinutes")}
              className={`${FIELD} w-14 text-right tabular-nums`}
              key={rule.matchMinutes}
              defaultValue={rule.matchMinutes}
              onBlur={(event) => {
                const minutes = Math.round(Number(event.target.value));
                if (minutes >= 1 && minutes <= 240 && minutes !== rule.matchMinutes) patch(index, { matchMinutes: minutes });
                else event.target.value = String(rule.matchMinutes);
              }}
              onKeyDown={(event) => {
                if (event.key === "Enter") event.currentTarget.blur();
              }}
            />
            <button
              type="button"
              onClick={() => remove(index)}
              aria-label={`${rule.label} — ${t("remove")}`}
              className="rounded-lg border border-white/10 px-2 py-0.5 text-xs transition hover:border-white/25"
            >
              ✕
            </button>
          </li>
        ))}
      </ul>

      <form
        className="mt-2 flex flex-wrap items-center gap-2 text-xs"
        onSubmit={(event) => {
          event.preventDefault();
          add(draft);
        }}
      >
        <input
          className={`${FIELD} min-w-0 flex-1 font-mono`}
          placeholder={t("gameAddExe")}
          aria-label={t("gameAddExe")}
          value={draft}
          onChange={(event) => setDraft(event.target.value)}
        />
        <button type="submit" className="rounded-lg border border-white/10 px-2.5 py-1 transition hover:border-white/25">
          {t("gameAdd")}
        </button>
        {offerFront ? (
          <button
            type="button"
            onClick={() => add(front)}
            className="rounded-lg border border-accent/40 px-2.5 py-1 text-accent transition hover:border-accent"
          >
            {t("gameAddFront", { exe: front })}
          </button>
        ) : null}
      </form>
      {problem ? (
        <p className="mt-1 text-xs text-red-400" role="status">
          {problem}
        </p>
      ) : null}
      {profiles.ignored.length ? (
        <div className="mt-3 flex flex-wrap items-center gap-1.5 text-xs text-neutral-400">
          <span>{t("gameIgnored")}</span>
          {profiles.ignored.map((exe) => (
            <button
              key={exe}
              type="button"
              title={t("gameUnignore")}
              onClick={() => {
                setProblem(null);
                save({ ...profiles, ignored: profiles.ignored.filter((e) => e !== exe) });
              }}
              className="rounded-full border border-white/10 px-2 py-0.5 font-mono text-[11px] transition hover:border-white/25"
            >
              {exe} ✕
            </button>
          ))}
        </div>
      ) : null}
      <p className="mt-2 text-xs text-neutral-500">{t("gameRateNote")}</p>
    </Section>
  );
}
