// Copyright (c) 2026 AxthrowA. All rights reserved.
import { afterEach, expect, it, vi } from "vitest";
import type { DeviceReading } from "./bridge";
import { withRemembered } from "./rememberedCards";

afterEach(() => vi.useRealTimers());

it("does not write the cards again only because they were read again", () => {
  vi.useFakeTimers({ now: 1_000_000_000_000 });
  const set = vi.spyOn(Storage.prototype, "setItem");
  const memory = new Map<string, DeviceReading>();
  const read = (image: string | null = null) =>
    withRemembered([{ ok: true, brandLabel: "Test", model: "Mouse", product: "Mouse", image, updatedAtMs: Date.now() } as DeviceReading], memory);
  read();
  expect(set).toHaveBeenCalledTimes(1);
  for (let minute = 0; minute < 59; minute += 1) {
    vi.advanceTimersByTime(60_000);
    read();
  }
  expect(set).toHaveBeenCalledTimes(1);
  vi.advanceTimersByTime(1_000);
  read("data:image/png;base64,AAAA");
  expect(set).toHaveBeenCalledTimes(2);
});
