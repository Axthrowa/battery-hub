// Copyright (c) 2026 AxthrowA. All rights reserved.
import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { expect, it } from "vitest";
import { useImageMap } from "./imageMap";

Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });

const HEADSET = "Rampage Çakır Kulaklık";
/** Its key in the versions that kept a-z and digits only. */
const OLD_KEY = "rampageakrkulaklk";

/** Opens the pictures over what is `stored`, then runs `use`. */
async function open(stored: Record<string, string>, use: (pictures: () => ReturnType<typeof useImageMap>) => Promise<void>) {
  localStorage.setItem("cardImages", JSON.stringify(stored));
  let pictures!: ReturnType<typeof useImageMap>;
  const Probe = () => {
    pictures = useImageMap("card-images.json", "cardImages");
    return null;
  };
  const root = createRoot(document.createElement("div"));
  await act(async () => root.render(createElement(Probe)));
  expect(pictures.ready).toBe(true);
  await use(() => pictures);
  await act(async () => root.unmount());
}

it("keeps a picture each for two names without a Latin letter", async () => {
  await open({}, async (pictures) => {
    await act(async () => pictures().setImage("Device Наушники", "headphones"));
    await act(async () => pictures().setImage("Device Колонка", "speaker"));
    expect(pictures().imageFor("Device Наушники")).toBe("headphones");
    expect(pictures().imageFor("Device Колонка")).toBe("speaker");
  });
});

it("still finds a picture stored under the old key, and does not replace it by itself", async () => {
  await open({ [OLD_KEY]: "chosen" }, async (pictures) => {
    expect(pictures().imageFor(HEADSET)).toBe("chosen");
    let replaced: boolean | undefined;
    await act(async () => {
      replaced = await pictures().setImageIfAbsent(HEADSET, "found");
    });
    expect(replaced).toBe(false);
    expect(pictures().imageFor(HEADSET)).toBe("chosen");
  });
});

it("removes a picture under both keys", async () => {
  await open({ [OLD_KEY]: "chosen" }, async (pictures) => {
    await act(async () => pictures().setImage(HEADSET, "newer"));
    await act(async () => pictures().clearImage(HEADSET));
    expect(pictures().imageFor(HEADSET)).toBeUndefined();
  });
});

it("leaves the settings their room in the browser's storage", async () => {
  await open({}, async (pictures) => {
    await act(async () => pictures().setImage("One", "small"));
    expect(localStorage.getItem("cardImages")).toContain("small");
    await act(async () => pictures().setImage("Two", "x".repeat(3_000_000)));
    expect(localStorage.getItem("cardImages")).toBeNull();
    expect(pictures().imageFor("One")).toBe("small");
  });
});

it("moves a picture from the old key with a rename", async () => {
  await open({ [OLD_KEY]: "chosen" }, async (pictures) => {
    await act(async () => pictures().moveImage(HEADSET, "Rampage RM-K3"));
    expect(pictures().imageFor("Rampage RM-K3")).toBe("chosen");
    expect(pictures().imageFor(HEADSET)).toBeUndefined();
  });
});
