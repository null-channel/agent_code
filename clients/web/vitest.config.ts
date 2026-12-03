// Tests run in jsdom with Testing Library, on the in-memory transport and the recorded
// fixtures. No network, no browser download. CSS is not processed (Tailwind is left out).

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
