// Copyright (c) 2026 AxthrowA. All rights reserved.
import { describe, expect, it } from "vitest";
import { addressRefused, plainHttpRemote } from "./address";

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

  // `src-tauri/src/net.rs` checks the same hosts.
  const url = (host: string) => `http://${/:.*:/.test(host) ? `[${host}]` : host}/x`;

  it.each([
    "192.168.1.5", "10.0.0.2", "172.16.4.1", "127.0.0.1", "169.254.1.1", "::1", "fd00::5", "fe80::1", "nas",
    "homeassistant.local", "box.lan", "hub.home.arpa", "x.internal", "localhost",
    "NAS.LAN", "nas.lan.", "192.168.1.5.", "3232235781", "0xC0A80105", "0300.0250.1.5", "192.168.1.5:80",
  ])("takes %s for this network", (host) => {
    expect(plainHttpRemote(url(host))).toBe(false);
  });

  it.each([
    "example.com", "8.8.8.8", "172.32.0.1", "2001:db8::1", "local.example.com",
    "Example.COM.", "ai.", "134744072", "0x08080808", "010.010.010.010", "::ffff:8.8.8.8", "0.0.0.0",
    "notlocal.lan.example.com", "192.168.1.5@example.com", "example.com:80", "example.com\\@192.168.1.5",
  ])("takes %s for the internet", (host) => {
    expect(plainHttpRemote(url(host))).toBe(true);
  });
});

describe("addressRefused", () => {
  it.each([
    "http://ntfy.example.com", "https://user:pass@ntfy.example.com", "https://user@ntfy.example.com", "http://[fe80::1%5]/",
    "https://[fe80::1%5]/", "https://", "https://nas:99999", "ftp://nas.lan", "ntfy.example.com", `https://nas/${"a".repeat(500)}`,
  ])("says nothing is sent to %s", (url) => {
    expect(addressRefused(url)).toBe(true);
  });

  it.each(["", " ", "https://ntfy.sh", " https://ntfy.sh/ ", "http://ntfy.lan:8080", "http://[fd00::5]:80/"])("accepts %j", (url) => {
    expect(addressRefused(url)).toBe(false);
  });
});
