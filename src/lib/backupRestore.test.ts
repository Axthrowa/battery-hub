// Copyright (c) 2026 AxthrowA. All rights reserved.
import { describe, expect, it } from "vitest";
import { createRestore } from "./backupRestore";
import type { RestoreDeps, RestoreState } from "./backupRestore";
import type { BackupSummary } from "./bridge";

const SUMMARY: BackupSummary = { changed: ["theme"], kept: [], devices: [], images: 0 };

function deferred() {
  let resolve!: () => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<void>((ok, no) => {
    resolve = ok;
    reject = no;
  });
  return { promise, resolve, reject };
}

function setup(over: Partial<RestoreDeps> = {}) {
  const calls: string[] = [];
  const states: RestoreState[] = [];
  const deps: RestoreDeps = {
    flush: async () => void calls.push("flush"),
    preview: async (content) => (calls.push(`preview:${content}`), SUMMARY),
    run: async (content) => void calls.push(`import:${content}`),
    hold: (on) => void calls.push(`hold:${on}`),
    reload: () => void calls.push("reload"),
    ...over,
  };
  const restore = createRestore(deps, (state) => states.push(state));
  return { restore, calls, states };
}

describe("restoring a backup", () => {
  it("writes the window's settings, then previews, and imports only after a confirm", async () => {
    const { restore, calls } = setup();
    await restore.choose(async () => "A");
    expect(calls).toEqual(["flush", "preview:A"]);
    expect(restore.state().pending).toEqual({ content: "A", summary: SUMMARY });
    await restore.confirm();
    expect(calls).toEqual(["flush", "preview:A", "flush", "hold:true", "import:A", "reload"]);
  });

  it("does not preview when the settings could not be written", async () => {
    const { restore, calls } = setup({ flush: async () => Promise.reject(new Error("no store")) });
    await restore.choose(async () => "A");
    expect(calls).toEqual([]);
    expect(restore.state()).toEqual({ pending: null, busy: false, error: "no store" });
  });

  it("does not import, or hold writes, when the final write fails", async () => {
    let fail = false;
    const { restore, calls } = setup({ flush: async () => (fail ? Promise.reject(new Error("disk")) : undefined) });
    await restore.choose(async () => "A");
    fail = true;
    await restore.confirm();
    expect(calls).toEqual(["preview:A"]);
    expect(restore.state()).toEqual({ pending: null, busy: false, error: "disk" });
  });

  it("ignores a second confirm while the import runs", async () => {
    const running = deferred();
    const { restore, calls } = setup({ run: async (content) => (calls.push(`import:${content}`), running.promise) });
    await restore.choose(async () => "A");
    const first = restore.confirm();
    await restore.confirm();
    running.resolve();
    await first;
    expect(calls.filter((call) => call.startsWith("import"))).toEqual(["import:A"]);
    expect(calls.filter((call) => call === "reload")).toHaveLength(1);
    expect(restore.state().busy).toBe(true);
  });

  it("ignores cancel while the import runs", async () => {
    const running = deferred();
    const { restore } = setup({ run: () => running.promise });
    await restore.choose(async () => "A");
    const confirming = restore.confirm();
    await Promise.resolve();
    expect(restore.cancel()).toBe(false);
    expect(restore.state().pending).not.toBeNull();
    running.resolve();
    await confirming;
  });

  it("cancels an idle panel", async () => {
    const { restore } = setup();
    await restore.choose(async () => "A");
    expect(restore.cancel()).toBe(true);
    expect(restore.state().pending).toBeNull();
  });

  it("drops the first file's panel at once when a second is picked, and a damaged second leaves nothing to confirm", async () => {
    const second = deferred();
    const { restore, calls, states } = setup({
      preview: async (content) => (content === "B" ? second.promise.then(() => SUMMARY) : SUMMARY),
    });
    await restore.choose(async () => "A");
    const choosing = restore.choose(async () => "B");
    await Promise.resolve();
    await Promise.resolve();
    // Still previewing the second: the first panel is already gone.
    expect(restore.state()).toMatchObject({ pending: null, busy: true });
    expect(states.filter((state) => state.busy).every((state) => state.pending === null)).toBe(true);
    second.reject("damaged");
    await choosing;
    expect(restore.state()).toEqual({ pending: null, busy: false, error: "damaged" });
    await restore.confirm();
    expect(calls).toEqual(["flush", "flush"]);
  });

  it("discards a preview whose settings changed while it was read or compared", async () => {
    const reading = deferred();
    const a = setup();
    const first = a.restore.choose(async () => (await reading.promise, "A"));
    a.restore.settingsChanged();
    reading.resolve();
    await first;
    expect(a.restore.state()).toEqual({ pending: null, busy: false, error: null });
    expect(a.calls).toEqual([]);

    const comparing = deferred();
    const b = setup({ preview: async () => (await comparing.promise, SUMMARY) });
    const second = b.restore.choose(async () => "A");
    await Promise.resolve();
    await Promise.resolve();
    b.restore.settingsChanged();
    comparing.resolve();
    await second;
    expect(b.restore.state()).toEqual({ pending: null, busy: false, error: null });
  });

  it("closes an open panel when the settings change", async () => {
    const { restore } = setup();
    await restore.choose(async () => "A");
    restore.settingsChanged();
    expect(restore.state().pending).toBeNull();
  });

  it("can forget an old error", async () => {
    const { restore } = setup({ flush: async () => Promise.reject(new Error("x")) });
    await restore.choose(async () => "A");
    restore.clearError();
    expect(restore.state().error).toBeNull();
  });

  it("releases the hold and shows the error when the import fails", async () => {
    const { restore, calls } = setup({ run: async () => Promise.reject("The backup's settings is damaged.") });
    await restore.choose(async () => "A");
    await restore.confirm();
    expect(calls).toEqual(["flush", "preview:A", "flush", "hold:true", "hold:false"]);
    expect(restore.state()).toEqual({ pending: null, busy: false, error: "The backup's settings is damaged." });
  });
});
