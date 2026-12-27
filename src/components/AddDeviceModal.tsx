// Copyright (c) 2026 AxthrowA. All rights reserved.
import { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { useDialog } from "../hooks/useDialog";
import { BrandLogo } from "./BrandLogo";
import type { CandidateValue, DeviceCandidate, DeviceReading, LearnedDevice } from "../lib/bridge";
import type { CardKeys } from "../lib/cardKeys";
import {
  addLearnedDevice,
  deviceReportCanSend,
  learnedSharePreview,
  shareLearnedDevice,
  learnedDevices,
  removeLearnedDevice,
  requestRefresh,
  scanDevices,
} from "../lib/bridge";

interface AddDeviceModalProps {
  open: boolean;
  onClose: () => void;
  monitored: DeviceReading[];
  logoFor: (name: string) => string | undefined;
  onPickLogo: (name: string) => Promise<void>;
  onClearLogo: (name: string) => Promise<void>;
  /** `keys`: the card's old and new ones, when the name changed them. */
  onRename: (fromName: string, toName: string, keys: [CardKeys, CardKeys] | null) => Promise<void>;
}

function deviceKey(candidate: DeviceCandidate, value: CandidateValue) {
  const hex = (n: number, width: number) => n.toString(16).toUpperCase().padStart(width, "0");
  return [
    hex(candidate.vendorId, 4),
    hex(candidate.productId, 4),
    hex(value.usagePage, 4),
    hex(value.reportId, 2),
    value.byteOffset,
  ].join(":");
}

function sameHardware(candidate: DeviceCandidate, device: DeviceReading) {
  if (candidate.vendorId && device.vendorId && candidate.vendorId === device.vendorId) {
    if (!candidate.productId || !device.productId || candidate.productId === device.productId) {
      return true;
    }
  }
  const name = candidate.name.trim().toLowerCase();
  return [device.product, device.model, `${device.brandLabel} ${device.model}`]
    .some((value) => value.trim().toLowerCase() === name);
}

function deviceTitle(device: DeviceReading) {
  const model = device.model.trim();
  if (model && device.brandLabel && !model.toLowerCase().includes(device.brandLabel.toLowerCase())) {
    return `${device.brandLabel} ${model}`;
  }
  return model || device.product.trim() || device.brandLabel;
}

/** Where a value sits in the device's reports; the same place across scans. */
const valueLocation = (value: CandidateValue) =>
  `${value.interface}:${value.usagePage}:${value.usage}:${value.reportId}:${value.byteOffset}`;

export function AddDeviceModal({
  open,
  onClose,
  monitored,
  logoFor,
  onPickLogo,
  onClearLogo,
  onRename,
}: AddDeviceModalProps) {
  const { t } = useTranslation();
  const [scanning, setScanning] = useState(false);
  const [scanned, setScanned] = useState(false);
  const [candidates, setCandidates] = useState<DeviceCandidate[]>([]);
  const [added, setAdded] = useState<LearnedDevice[]>([]);
  const [picked, setPicked] = useState<Record<string, number>>({});
  const [names, setNames] = useState<Record<string, string>>({});
  // Guided calibration: the values before the user changes the battery's
  // state (cable in, device off and on), then the locations that moved.
  const [baseline, setBaseline] = useState<Record<string, Record<string, number>>>({});
  const [moved, setMoved] = useState<Record<string, string[]>>({});
  // Sharing with the catalogue: only in builds that know the relay, and only
  // after the exact text that would be sent has been shown and accepted.
  const [canShare, setCanShare] = useState(false);
  const [sharing, setSharing] = useState<{ id: string; preview: string } | null>(null);
  /** Why the candidate or the taught device with this id was not saved. */
  const [saveError, setSaveError] = useState<{ id: string; text: string } | null>(null);
  const [shareResult, setShareResult] = useState<{ id: string; ok: boolean; text: string } | null>(null);

  useEffect(() => {
    if (!open) return;
    void learnedDevices().then((list) => setAdded(list ?? []));
    void deviceReportCanSend().then(setCanShare).catch(() => setCanShare(false));
  }, [open]);

  const askToShare = useCallback(async (id: string) => {
    setShareResult(null);
    try {
      setSharing({ id, preview: await learnedSharePreview(id) });
    } catch (error) {
      setShareResult({ id, ok: false, text: String(error) });
    }
  }, []);

  const share = useCallback(async (id: string) => {
    setSharing(null);
    try {
      await shareLearnedDevice(id);
      setShareResult({ id, ok: true, text: t("shareSent") });
    } catch (error) {
      setShareResult({ id, ok: false, text: String(error) });
    }
  }, [t]);

  const scan = useCallback(async () => {
    setScanning(true);
    const found = await scanDevices();
    setCandidates(found ?? []);
    setScanned(true);
    setScanning(false);
  }, []);

  const startCalibration = (candidate: DeviceCandidate) => {
    setMoved(({ [candidate.id]: _, ...rest }) => rest);
    setBaseline((current) => ({
      ...current,
      [candidate.id]: Object.fromEntries(candidate.values.map((value) => [valueLocation(value), value.percent])),
    }));
  };

  const finishCalibration = async (candidate: DeviceCandidate) => {
    const before = baseline[candidate.id];
    if (!before) return;
    setScanning(true);
    const found = (await scanDevices()) ?? [];
    setCandidates(found);
    setScanned(true);
    setScanning(false);
    const now = found.find((item) => item.id === candidate.id);
    const changed = (now?.values ?? [])
      .filter((value) => valueLocation(value) in before && before[valueLocation(value)] !== value.percent)
      .map(valueLocation);
    setMoved((current) => ({ ...current, [candidate.id]: changed }));
    setBaseline(({ [candidate.id]: _, ...rest }) => rest);
    if (now && changed.length > 0) {
      setPicked((current) => ({
        ...current,
        [candidate.id]: now.values.findIndex((value) => valueLocation(value) === changed[0]),
      }));
    }
  };

  const save = useCallback(async (id: string, device: LearnedDevice) => {
    setSaveError(null);
    try {
      const saved = await addLearnedDevice(device);
      setAdded(saved.devices);
      return saved;
    } catch (error) {
      setSaveError({ id, text: t("deviceSaveFailed", { error: String(error) }) });
      return null;
    }
  }, [t]);

  const add = useCallback(
    async (candidate: DeviceCandidate, value: CandidateValue) => {
      const saved = await save(candidate.id, {
        id: deviceKey(candidate, value),
        name: (names[candidate.id] ?? candidate.name).trim() || candidate.name,
        vendorId: candidate.vendorId,
        productId: candidate.productId,
        usagePage: value.usagePage,
        usage: value.usage,
        interface: value.interface,
        reportId: value.reportId,
        byteOffset: value.byteOffset,
        maxValue: 100,
      });
      if (!saved) return;
      setCandidates((current) =>
        current.map((item) => (item.id === candidate.id ? { ...item, added: true } : item)),
      );
      void requestRefresh();
    },
    [names, save],
  );

  const rename = useCallback(async (device: LearnedDevice, name: string) => {
    const trimmed = name.trim();
    if (!trimmed || trimmed === device.name) return;
    // The backend upserts by id, so re-adding with a new name renames it.
    const saved = await save(device.id, { ...device, name: trimmed });
    if (!saved) return;
    await onRename(device.name, trimmed, saved.renamed);
    void requestRefresh();
  }, [onRename, save]);

  const drop = useCallback(async (id: string) => {
    const list = await removeLearnedDevice(id);
    if (list) setAdded(list);
    void requestRefresh();
  }, []);

  const panel = useDialog<HTMLDivElement>(open, onClose);
  if (!open) return null;

  const addable = candidates.filter((item) => !item.automatic && item.values.length > 0);
  const automatic = candidates.filter(
    (item) => item.automatic && !monitored.some((device) => sameHardware(item, device)),
  );

  return (
    <div
      className="fixed inset-0 z-50 flex items-end justify-center bg-black/60 backdrop-blur-sm sm:items-center"
      onClick={onClose}
    >
      <div
        ref={panel}
        className="theme-dialog flex max-h-[85vh] w-full max-w-sm flex-col rounded-2xl border border-white/10 bg-ink-900/95 p-5 shadow-2xl shadow-black/60"
        role="dialog"
        aria-modal="true"
        aria-labelledby="add-device-title"
        tabIndex={-1}
        onClick={(event) => event.stopPropagation()}
      >
        <div className="mb-4 flex items-center justify-between">
          <h2 id="add-device-title" className="text-base font-semibold text-neutral-100">{t("addDeviceTitle")}</h2>
          <button
            type="button"
            onClick={onClose}
            className="grid h-8 w-8 place-items-center rounded-lg text-neutral-400 transition hover:bg-white/10 hover:text-neutral-100"
            aria-label={t("close")}
          >
            ✕
          </button>
        </div>

        <p className="mb-3 text-xs text-neutral-500">{t("addDeviceHint")}</p>

        <button
          type="button"
          onClick={() => void scan()}
          disabled={scanning}
          className="mb-4 w-full rounded-xl bg-accent py-2.5 text-sm font-semibold text-ink-950 transition hover:brightness-110 disabled:cursor-not-allowed disabled:opacity-50"
        >
          {scanning ? t("scanning") : scanned ? t("scanAgain") : t("scan")}
        </button>

        <div className="min-h-0 flex-1 overflow-y-auto pr-0.5">
          {monitored.length > 0 ? (
            <section className="mb-4">
              <p className="mb-2 text-xs font-medium tracking-wide text-neutral-400 uppercase">
                {t("watchedNow")}
              </p>
              {monitored.map((device) => (
                <div
                  key={device.deviceId || `${device.vendorId}-${device.product}`}
                  className="mb-2 rounded-xl border border-white/10 bg-ink-850/60 px-3 py-2"
                >
                  <p className="text-sm text-neutral-100">{deviceTitle(device)}</p>
                  <p className="text-[10px] text-neutral-500">
                    {device.ok ? t("alreadyWatched") : t("receiverNoBattery")}
                  </p>
                </div>
              ))}
            </section>
          ) : null}

          {scanned && addable.length === 0 && automatic.length === 0 ? (
            <p className="rounded-xl border border-white/8 bg-ink-850/50 px-3 py-3 text-center text-xs text-neutral-500">
              {t("scanEmpty")}
            </p>
          ) : null}

          {automatic.map((candidate) => (
            <section key={candidate.id} className="mb-3 rounded-xl border border-white/10 bg-ink-850/60 px-3 py-2">
              <p className="text-sm text-neutral-100">{names[candidate.id] ?? candidate.name}</p>
              <p className="text-[10px] text-neutral-500">{t("receiverNoBattery")}</p>
            </section>
          ))}

          {addable.map((candidate) => {
            const chosen = picked[candidate.id] ?? 0;
            const value = candidate.values[chosen];
            return (
              <section
                key={candidate.id}
                className="mb-3 rounded-xl border border-white/10 bg-ink-850/60 p-3"
              >
                <div className="mb-2 flex items-center gap-2">
                  <BrandLogo
                    brand="generic"
                    size={18}
                    logo={logoFor(names[candidate.id] ?? candidate.name)}
                    onPick={() => void onPickLogo(names[candidate.id] ?? candidate.name)}
                    onClear={() => void onClearLogo(names[candidate.id] ?? candidate.name)}
                    pickLabel={t("pickLogo")}
                    clearLabel={t("removeLogo")}
                  />
                  <span className="text-[10px] text-neutral-500">{t("logoHint")}</span>
                </div>
                <input
                  value={names[candidate.id] ?? candidate.name}
                  onChange={(event) =>
                    setNames((current) => ({ ...current, [candidate.id]: event.target.value }))
                  }
                  aria-label={t("deviceName")}
                  className="mb-1 w-full rounded-lg border border-white/10 bg-black/30 px-2 py-1.5 text-sm text-neutral-100 outline-none focus:border-accent/50"
                />
                <p className="mb-1 text-[10px] text-neutral-500">{t("deviceNameHint")}</p>
                <p className="mb-2 text-[10px] tracking-wide text-neutral-600 uppercase">
                  {candidate.id}
                </p>

                <p className="mb-2 text-xs text-neutral-400">{t("pickValueHint")}</p>
                <div className="mb-3 flex flex-wrap gap-1.5">
                  {candidate.values.map((item, index) => {
                    const active = index === chosen;
                    const changed = moved[candidate.id]?.includes(valueLocation(item));
                    return (
                      <button
                        key={`${item.reportId}-${item.byteOffset}-${index}`}
                        type="button"
                        onClick={() =>
                          setPicked((current) => ({ ...current, [candidate.id]: index }))
                        }
                        aria-label={changed ? t("calibrateChangedValue", { percent: item.percent }) : undefined}
                        className={`rounded-lg border px-2.5 py-1 text-xs transition ${
                          active
                            ? "border-accent/60 bg-accent/15 text-accent"
                            : "border-white/10 text-neutral-400 hover:border-white/25"
                        } ${changed ? "ring-2 ring-amber-400/70" : ""}`}
                      >
                        %{item.percent}
                        {changed ? " ↕" : null}
                      </button>
                    );
                  })}
                </div>

                <div className="mb-3 rounded-lg border border-white/8 bg-black/20 p-2 text-[11px] text-neutral-400">
                  {baseline[candidate.id] ? (
                    <>
                      <p className="mb-1.5">{t("calibrateStep")}</p>
                      <button
                        type="button"
                        disabled={scanning}
                        onClick={() => void finishCalibration(candidate)}
                        className="rounded-lg border border-white/10 px-2.5 py-1 text-xs text-neutral-200 transition hover:border-white/25 disabled:opacity-40"
                      >
                        {scanning ? t("scanning") : t("calibrateCheck")}
                      </button>
                    </>
                  ) : (
                    <>
                      <p className="mb-1.5">{t("calibrateHint")}</p>
                      <button
                        type="button"
                        onClick={() => startCalibration(candidate)}
                        className="rounded-lg border border-white/10 px-2.5 py-1 text-xs text-neutral-200 transition hover:border-white/25"
                      >
                        {t("calibrateStart")}
                      </button>
                    </>
                  )}
                  {moved[candidate.id] ? (
                    <p className="mt-1.5" role="status">
                      {moved[candidate.id].length > 0
                        ? t("calibrateFound", { count: moved[candidate.id].length })
                        : t("calibrateNone")}
                    </p>
                  ) : null}
                </div>

                <button
                  type="button"
                  disabled={!value || candidate.added}
                  onClick={() => value && void add(candidate, value)}
                  className="w-full rounded-lg border border-accent/40 py-2 text-xs font-semibold text-accent transition hover:bg-accent/10 disabled:cursor-not-allowed disabled:opacity-40"
                >
                  {candidate.added ? t("alreadyAdded") : t("add")}
                </button>
                {saveError?.id === candidate.id ? (
                  <p className="mt-2 text-xs text-red-400" role="alert">{saveError.text}</p>
                ) : null}
              </section>
            );
          })}

          {added.length > 0 ? (
            <section className="mt-4 border-t border-white/8 pt-3">
              <p className="text-xs font-medium tracking-wide text-neutral-400 uppercase">
                {t("addedDevices")}
              </p>
              <p className="mb-2 text-[10px] text-neutral-600">{t("renameHint")}</p>
              {added.map((device) => (
                <div
                  key={device.id}
                  className="mb-1.5 flex items-center justify-between gap-2 rounded-lg border border-white/8 bg-ink-850/50 px-3 py-2"
                >
                  <BrandLogo
                    brand="generic"
                    size={16}
                    logo={logoFor(device.name)}
                    onPick={() => void onPickLogo(device.name)}
                    onClear={() => void onClearLogo(device.name)}
                    pickLabel={t("pickLogo")}
                    clearLabel={t("removeLogo")}
                  />
                  <input
                    defaultValue={device.name}
                    aria-label={t("deviceName")}
                    onBlur={(event) => void rename(device, event.target.value)}
                    onKeyDown={(event) => {
                      if (event.key === "Enter") event.currentTarget.blur();
                    }}
                    className="min-w-0 flex-1 truncate rounded-md bg-transparent px-1 py-0.5 text-xs text-neutral-300 outline-none transition hover:bg-white/5 focus:bg-black/30 focus:text-neutral-100"
                  />
                  {canShare ? (
                    <button
                      type="button"
                      onClick={() => void askToShare(device.id)}
                      className="shrink-0 rounded-md px-2 py-1 text-[11px] text-neutral-400 transition hover:bg-white/10 hover:text-accent"
                    >
                      {t("share")}
                    </button>
                  ) : null}
                  <button
                    type="button"
                    onClick={() => void drop(device.id)}
                    className="shrink-0 rounded-md px-2 py-1 text-[11px] text-neutral-500 transition hover:bg-white/10 hover:text-red-300"
                  >
                    {t("remove")}
                  </button>
                </div>
              ))}
              {added.some((device) => device.id === saveError?.id) ? (
                <p className="mt-2 text-xs text-red-400" role="alert">{saveError?.text}</p>
              ) : null}
              {sharing ? (
                <div className="mt-2 rounded-lg border border-accent/30 bg-black/20 p-2.5" role="group" aria-label={t("shareTitle")}>
                  <p className="text-xs text-neutral-200">{t("shareTitle")}</p>
                  <p className="mt-1 text-[11px] text-neutral-400">{t("shareConsent")}</p>
                  <pre className="mt-2 max-h-40 overflow-auto rounded-md bg-black/40 p-2 font-mono text-[10px] text-neutral-300">
                    {sharing.preview}
                  </pre>
                  <div className="mt-2 flex gap-2">
                    <button
                      type="button"
                      onClick={() => void share(sharing.id)}
                      className="rounded-lg border border-current/30 px-2.5 py-1 text-xs text-emerald-300 transition hover:border-current/60"
                    >
                      {t("shareSend")}
                    </button>
                    <button
                      type="button"
                      onClick={() => setSharing(null)}
                      className="rounded-lg border border-current/30 px-2.5 py-1 text-xs text-neutral-400 transition hover:border-current/60"
                    >
                      {t("deviceReportCancel")}
                    </button>
                  </div>
                </div>
              ) : null}
              {shareResult ? (
                <p className={`mt-2 text-xs ${shareResult.ok ? "text-emerald-400" : "text-red-400"}`} role="status">
                  {shareResult.text}
                </p>
              ) : null}
            </section>
          ) : null}
        </div>
      </div>
    </div>
  );
}
