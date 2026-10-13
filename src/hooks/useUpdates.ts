// Copyright (c) 2026 AxthrowA. All rights reserved.
import { useCallback, useEffect, useState } from "react";
import {
  EVENT_UPDATE,
  checkForUpdate,
  getUpdateStatus,
  installUpdate,
  onEvent,
  openReleasesPage,
} from "../lib/bridge";
import type { UpdateStatus } from "../lib/bridge";

/** The tray's updater, the same in every window: the footer, the tray card
 *  and Settings all show one state and drive one check or install. */
export function useUpdates() {
  const [status, setStatus] = useState<UpdateStatus | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let live = true;
    void getUpdateStatus().then((found) => {
      if (live && found) setStatus(found);
    });
    const off = onEvent<UpdateStatus>(EVENT_UPDATE, (next) => {
      if (!live) return;
      setStatus(next);
      setError(next.error);
    });
    return () => {
      live = false;
      void off.then((stop) => stop());
    };
  }, []);

  const check = useCallback(async () => {
    setError(null);
    try {
      setStatus(await checkForUpdate());
    } catch (err) {
      setError(String(err));
    }
  }, []);

  /** A copy the setup program did not install is sent to the download page. */
  const install = useCallback(async () => {
    setError(null);
    if (status && !status.installable) {
      void openReleasesPage();
      return;
    }
    try {
      await installUpdate();
    } catch (err) {
      setError(String(err));
    }
  }, [status]);

  const phase = status?.phase ?? "idle";
  const percent =
    phase === "downloading" && status?.total ? Math.min(100, Math.round((status.downloaded / status.total) * 100)) : null;
  return { status, phase, percent, error, busy: phase !== "idle", check, install };
}
