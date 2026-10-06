// Copyright (c) 2026 AxthrowA. All rights reserved.
import { defineConfig } from "vitest/config";

// Kept apart from vite.config.ts, which is shaped around `tauri dev` (fixed
// port, Tailwind); the tests need only a DOM.
export default defineConfig({
  test: {
    environment: "jsdom",
    include: ["src/**/*.test.ts"],
  },
});
