// Bundles main.ts and the driver SDK into dist/main.mjs, which plain Node runs.
// AGENTCODE_SRC is the agentcode source checkout (default ~/code/agentcode).
const src = process.env.AGENTCODE_SRC ?? `${process.env.HOME}/code/agentcode`;

export default {
  resolve: {
    alias: { "@agentcode/driver-sdk": `${src}/packages/driver-sdk/src/index.ts` },
  },
  build: {
    ssr: "main.ts",
    outDir: "dist",
    target: "node18",
    minify: false,
    rollupOptions: { output: { entryFileNames: "main.mjs", format: "es" } },
  },
  ssr: { noExternal: true },
};
