// Tests run in jsdom against a fake shell (`src/test/fake-host.ts`) and the recorded
// scenarios in fixtures/. No Tauri, no network, no window.

import { defineConfig } from "vitest/config";

export default defineConfig({
  test: {
    environment: "jsdom",
    include: ["src/**/*.test.{ts,tsx}"],
    setupFiles: ["src/test/setup.ts"],
    css: false,
    restoreMocks: true,
  },
});
