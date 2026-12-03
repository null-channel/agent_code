// Bundles the bridge into one file, dist/main.mjs, that plain Node runs:
//   pnpm --filter @agentcode/driver-claude run build
//   node drivers/claude/dist/main.mjs
// Our own code and the workspace packages are bundled. The Claude Agent SDK is NOT: it stays an
// ordinary npm dependency, installed by the user's package manager and loaded from node_modules
// at run time (it is licensed under Anthropic's own terms, so it is never vendored or bundled).
import { defineConfig } from "vite";

export default defineConfig({
  build: {
    ssr: "src/main.ts",
    outDir: "dist",
    emptyOutDir: true,
    target: "node18",
    minify: false,
    rollupOptions: {
      external: [/^@anthropic-ai\//, /^node:/],
      output: { entryFileNames: "main.mjs", format: "es" },
    },
  },
  ssr: {
    noExternal: [/^@agentcode\//],
    external: ["@anthropic-ai/claude-agent-sdk"],
  },
});
