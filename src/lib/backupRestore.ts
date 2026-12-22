// Copyright (c) 2026 AxthrowA. All rights reserved.
import type { BackupSummary } from "./bridge";

/** What the sequence needs from the window, passed in so it can be tested. */
export interface RestoreDeps {
  /** Writes the settings the window runs with to the store; rejects when it cannot. */
  flush: () => Promise<void>;
  preview: (content: string) => Promise<BackupSummary>;
  run: (content: string) => Promise<void>;
  /** While held, nothing in this window writes a store. */
  hold: (on: boolean) => void;
  reload: () => void;
}

export interface RestoreState {
  pending: { content: string; summary: BackupSummary } | null;
  busy: boolean;
  error: string | null;
}

/** Rust rejects with text; anything thrown here is an Error whose message is the text. */
const messageOf = (error: unknown) => (error instanceof Error ? error.message : String(error));

/**
 * Restore from a backup: write what the window holds, preview, ask, write
 * again, stop the window's own writes, import, reload. `busy` stays set after
 * a successful import: the page is about to go.
 */
export function createRestore(deps: RestoreDeps, onChange: (state: RestoreState) => void) {
  let state: RestoreState = { pending: null, busy: false, error: null };
  // Raised when the settings change: a preview started before that compares against old ones.
  let generation = 0;
  const set = (patch: Partial<RestoreState>) => {
    state = { ...state, ...patch };
    onChange(state);
  };

  return {
    state: () => state,

    /** A file was picked; its panel replaces any earlier one at once. */
    async choose(read: () => Promise<string>) {
      if (state.busy) return;
      const started = (generation += 1);
      set({ pending: null, busy: true, error: null });
      try {
        const content = await read();
        if (started !== generation) return set({ busy: false });
        await deps.flush();
        if (started !== generation) return set({ busy: false });
        const summary = await deps.preview(content);
        set(started === generation ? { pending: { content, summary }, busy: false } : { busy: false });
      } catch (error) {
        set({ busy: false, error: messageOf(error) });
      }
    },

    async confirm() {
      const pending = state.pending;
      if (!pending || state.busy) return;
      set({ busy: true, error: null });
      let held = false;
      try {
        await deps.flush();
        // From here the store holds the window's last write: a later one from
        // this window would put its old copy over the import.
        deps.hold(true);
        held = true;
        await deps.run(pending.content);
        deps.reload();
      } catch (error) {
        if (held) deps.hold(false);
        set({ pending: null, busy: false, error: messageOf(error) });
      }
    },

    /** The settings the window runs with changed: an open panel, or a preview on its way, is out of date. */
    settingsChanged() {
      generation += 1;
      if (!state.busy && state.pending) set({ pending: null });
    },

    clearError() {
      if (state.error) set({ error: null });
    },

    /** False while a step runs: it cannot be taken back then. */
    cancel() {
      if (state.busy) return false;
      set({ pending: null });
      return true;
    },
  };
}
