// Copyright (c) 2026 AxthrowA. All rights reserved.
import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import { DEFAULT_GAME_PROFILES, type GameProfiles } from "../../lib/gameProfile";
import { GamesTab } from "./GamesTab";

const update = vi.hoisted(() => vi.fn());
const rule = { exe: "cs2.exe", label: "CS2", rateHz: 4000, dpi: null, matchMinutes: 45 };
vi.mock("../../context/SettingsContext", () => ({
  useSettings: () => ({ settings: { gameProfiles: { ...DEFAULT_GAME_PROFILES, rules: [rule] } }, update }),
}));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

it("lets the match length be cleared and typed again", async () => {
  const host = document.body.appendChild(document.createElement("div"));
  await act(async () => createRoot(host).render(createElement(GamesTab)));
  const field = host.querySelector<HTMLInputElement>('input[max="240"]')!;
  const type = (text: string) =>
    act(async () => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(field, text);
      field.dispatchEvent(new Event("input", { bubbles: true }));
    });
  const leave = () => act(async () => field.dispatchEvent(new FocusEvent("focusout", { bubbles: true })));

  await type("");
  expect(field.value).toBe("");
  await type("3");
  await type("30");
  expect(update).not.toHaveBeenCalled();
  await leave();
  expect(update).toHaveBeenCalledOnce();
  expect((update.mock.calls[0][0] as { gameProfiles: GameProfiles }).gameProfiles.rules[0].matchMinutes).toBe(30);

  await type("");
  await leave();
  expect(field.value).toBe("45");
  expect(update).toHaveBeenCalledOnce();
});
