// Copyright (c) 2026 AxthrowA. All rights reserved.
import { describe, expect, it } from "vitest";
import { plainHttpRemote } from "./address";

describe("plainHttpRemote", () => {
  it("warns only about http:// beyond the home network", () => {
    expect(plainHttpRemote("http://example.com/hook")).toBe(true);
    expect(plainHttpRemote("http://8.8.8.8:80/x")).toBe(true);
    expect(plainHttpRemote("https://example.com/hook")).toBe(false);
    expect(plainHttpRemote("http://homeassistant.local:8123/api/webhook/x")).toBe(false);
    expect(plainHttpRemote("http://192.168.1.10:8123/x")).toBe(false);
    expect(plainHttpRemote("http://172.20.0.2/x")).toBe(false);
    expect(plainHttpRemote("http://172.32.0.2/x")).toBe(true);
    expect(plainHttpRemote("http://127.0.0.1:8080")).toBe(false);
    expect(plainHttpRemote("http://[::1]:8080/")).toBe(false);
    expect(plainHttpRemote("http://nas:8080")).toBe(false);
    expect(plainHttpRemote("")).toBe(false);
  });
});
