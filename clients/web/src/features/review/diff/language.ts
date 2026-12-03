// The highlight.js language for a file path, from its extension or name. The path is only
// used as a lookup key; an unknown one means no highlighting.

import { own } from "../../../common/lookup";

const BY_EXTENSION: Readonly<Record<string, string>> = {
  rs: "rust",
  ts: "typescript",
  tsx: "typescript",
  mts: "typescript",
  cts: "typescript",
  js: "javascript",
  jsx: "javascript",
  mjs: "javascript",
  cjs: "javascript",
  json: "json",
  jsonc: "json",
  lua: "lua",
  py: "python",
  go: "go",
  c: "c",
  h: "c",
  cc: "cpp",
  cpp: "cpp",
  hpp: "cpp",
  java: "java",
  kt: "kotlin",
  rb: "ruby",
  php: "php",
  cs: "csharp",
  swift: "swift",
  sh: "bash",
  bash: "bash",
  zsh: "bash",
  css: "css",
  scss: "scss",
  less: "less",
  html: "xml",
  xml: "xml",
  svg: "xml",
  md: "markdown",
  yml: "yaml",
  yaml: "yaml",
  toml: "ini",
  ini: "ini",
  sql: "sql",
  pl: "perl",
  r: "r",
  diff: "diff",
  patch: "diff",
};

const BY_NAME: Readonly<Record<string, string>> = {
  makefile: "makefile",
  dockerfile: "dockerfile",
  justfile: "makefile",
};

/** The language for `path`, or undefined. */
export function languageOf(path: string): string | undefined {
  const name = (path.split("/").pop() ?? "").toLowerCase();
  const byName = own(BY_NAME, name);
  if (byName !== undefined) return byName;
  const dot = name.lastIndexOf(".");
  if (dot <= 0) return undefined;
  return own(BY_EXTENSION, name.slice(dot + 1));
}
