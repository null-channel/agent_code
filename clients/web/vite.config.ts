// Build and dev server for the web UI.
//
//   pnpm --filter @agentcode/web build   -> dist/, served by `agentcode serve --web clients/web/dist`
//   pnpm --filter @agentcode/web dev     -> http://localhost:5173, proxying /ws and /healthz to
//                                          a local server (AGENTCODE_SERVER, default
//                                          http://127.0.0.1:7433)
//
// `base: "./"` makes every asset path relative, so the same build works at `/`, under a
// sub-path behind a proxy, and inside the desktop shell. Routing is in the URL hash, so the
// server never needs to know the app's routes.

import tailwindcss from "@tailwindcss/vite";
import { defineConfig } from "vite";

const server = process.env.AGENTCODE_SERVER ?? "http://127.0.0.1:7433";

export default defineConfig({
  base: "./",
  plugins: [tailwindcss()],
  build: {
    outDir: "dist",
    assetsDir: "assets",
    emptyOutDir: true,
    target: "es2022",
    sourcemap: false,
    // Hashed file names are Vite's default; keep the first load small by letting lazy
    // imports (Markdown, syntax highlighting, feature code) become their own chunks.
    chunkSizeWarningLimit: 400,
  },
  server: {
    port: 5173,
    strictPort: false,
    proxy: {
      // The page's own origin is offered as the first server, so in development the
      // WebSocket goes through this proxy. The Origin header stays the dev server's
      // (a loopback origin, which the server allows).
      "/ws": { target: server, ws: true },
      "/healthz": { target: server },
    },
  },
});
