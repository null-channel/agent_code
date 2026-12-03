// The desktop window's page: the web app plus the desktop's own parts, built into dist/ for
// the shell to embed (tauri.conf.json `frontendDist`). Nothing is loaded from another host.
//
//   pnpm --filter @agentcode/desktop run build:web   -> dist/
//   pnpm --filter @agentcode/desktop run dev:web     -> http://localhost:5174 (`tauri dev`)

import { fileURLToPath } from "node:url";
import tailwindcss from "@tailwindcss/vite";
import { defineConfig, type Plugin } from "vite";

const webSrc = fileURLToPath(new URL("../web/src", import.meta.url));
const desktopSrc = fileURLToPath(new URL("./src", import.meta.url));

/**
 * Tailwind finds class names by scanning the project it is built from, and the web app
 * reaches this package through node_modules, which it skips. Point the web app's stylesheet
 * at both source trees while building here (nothing in clients/web changes).
 */
function scanWebSources(): Plugin {
  return {
    name: "agentcode-desktop:scan-web-sources",
    enforce: "pre",
    transform(code, id) {
      if (!id.split("?")[0]?.endsWith("/clients/web/src/styles.css")) return null;
      const sources = `@source ${JSON.stringify(webSrc)};\n@source ${JSON.stringify(desktopSrc)};\n`;
      return { code: `${sources}${code}`, map: null };
    },
  };
}

export default defineConfig({
  base: "./",
  plugins: [scanWebSources(), tailwindcss()],
  build: {
    outDir: "dist",
    assetsDir: "assets",
    emptyOutDir: true,
    // The shell's web views: WebKitGTK on Linux, WKWebView on macOS.
    target: "safari16",
    sourcemap: false,
    chunkSizeWarningLimit: 400,
  },
  clearScreen: false,
  server: { port: 5174, strictPort: true },
});
