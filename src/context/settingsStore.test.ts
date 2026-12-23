// Copyright (c) 2026 AxthrowA. All rights reserved.
import { describe, expect, it } from "vitest";
import { loadStored, PicturesNotMoved, savesPictures, saveStored, type StoreHandle } from "./SettingsContext";

const PICTURE = "data:image/jpeg;base64,AAAA";

function fakeStore(initial: Record<string, unknown> = {}, failing = false) {
  const data = { ...initial };
  const store: StoreHandle = {
    get: async <T,>(key: string) => data[key] as T | undefined,
    set: async (key: string, value: unknown) => {
      if (failing) throw new Error("disk full");
      data[key] = JSON.parse(JSON.stringify(value));
    },
    save: async () => {},
  };
  return { store, data };
}

describe("settings and their pictures", () => {
  it("moves the pictures out of settings written by 0.5.9 or older", async () => {
    const settings = fakeStore({ settings: { locale: "tr", backgroundImage: PICTURE } });
    const images = fakeStore();
    const loaded = await loadStored(settings.store, images.store, {} as never);
    expect(loaded.backgroundImage).toBe(PICTURE);
    expect(loaded.locale).toBe("tr");
    expect(images.data.backgrounds).toEqual({ backgroundImage: PICTURE, devicesImage: null });
    expect(settings.data.settings).not.toHaveProperty("backgroundImage");
  });

  it("keeps a stored picture the settings do not hold", async () => {
    const other = "data:image/png;base64,BBBB";
    const settings = fakeStore({ settings: { backgroundImage: PICTURE } });
    const images = fakeStore({ backgrounds: { backgroundImage: other, devicesImage: other } });
    const both = { backgroundImage: PICTURE, devicesImage: other };
    expect(await loadStored(settings.store, images.store, {} as never)).toMatchObject(both);
    expect(images.data.backgrounds).toEqual(both);
  });

  it("tells a failed move of the old pictures from a failed read", async () => {
    const settings = fakeStore({ settings: { backgroundImage: PICTURE } });
    await expect(loadStored(settings.store, fakeStore({}, true).store, {} as never)).rejects.toBeInstanceOf(PicturesNotMoved);
    const unreadable: StoreHandle = { ...settings.store, get: async () => Promise.reject(new Error("unreadable")) };
    await expect(loadStored(unreadable, fakeStore().store, {} as never)).rejects.not.toBeInstanceOf(PicturesNotMoved);
  });

  it("reads the pictures from their own file", async () => {
    const settings = fakeStore({ settings: { locale: "tr" } });
    const images = fakeStore({ backgrounds: { backgroundImage: PICTURE } });
    expect((await loadStored(settings.store, images.store, {} as never)).backgroundImage).toBe(PICTURE);
  });

  it("writes the pictures with any change until they have their own file", () => {
    expect(savesPictures({ locale: "en" }, false)).toBe(true);
    expect(savesPictures({ locale: "en" }, true)).toBe(false);
    expect(savesPictures({ backgroundImage: null }, true)).toBe(true);
  });

  it("keeps device settings writable unless read-only was chosen", async () => {
    const load = async (settings: object) =>
      (await loadStored(fakeStore({ settings }).store, fakeStore().store, {} as never)).deviceReadOnly;
    expect(await load({ deviceReadOnly: true })).toBe(true);
    expect(await load({ deviceReadOnly: "yes" })).toBe(false);
    expect(await load({})).toBe(false);
  });

  it("leaves the settings file alone when the pictures cannot be written", async () => {
    const settings = fakeStore({ settings: { locale: "tr" } });
    const images = fakeStore({}, true);
    const next = { ...(await loadStored(settings.store, fakeStore().store, {} as never)), locale: "en" as const, backgroundImage: PICTURE };
    await expect(saveStored(settings.store, images.store, next, true)).rejects.toThrow("disk full");
    expect(settings.data.settings).toEqual({ locale: "tr" });
    await saveStored(settings.store, fakeStore().store, next, false);
    expect(settings.data.settings).toMatchObject({ locale: "en" });
    expect(settings.data.settings).not.toHaveProperty("backgroundImage");
  });
});
