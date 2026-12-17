import installTestCopy from "../../../../../desktop/scripts/install-test-copy.sh?raw";
import { type Hook, newHook } from "./model";

export const templates = {
  custom: "Custom command",
  local: "Build & install Agentcode",
  test: "Install Agentcode test copy",
};
export type Template = keyof typeof templates;

const just = (recipe: string) => ["/usr/bin/env", "just", recipe];
const testSteps = [
  ["/usr/bin/env", "bash", "clients/desktop/scripts/build-app.sh"],
  ["/bin/bash", "-c", installTestCopy],
];

export function sessionButton(kind: Template, project_id?: string): Hook {
  return {
    ...newHook(),
    ...(project_id ? { project_id } : {}),
    name: kind === "custom" ? "" : kind === "local" ? "Build & install" : "Install test copy",
    on: ["manual"],
    when: {},
    workspace: true,
    timeout_secs: 3600,
    command: kind === "custom" ? [""] : just(kind === "local" ? "install" : "deps"),
    next_commands:
      kind === "custom" ? [] : kind === "local" ? [just("install-desktop")] : testSteps,
  };
}

export function installKind(hook: Hook) {
  for (const kind of ["local", "test"] as const) {
    const preset = sessionButton(kind);
    if (
      hook.workspace &&
      JSON.stringify([hook.command, ...hook.next_commands]) ===
        JSON.stringify([preset.command, ...preset.next_commands])
    )
      return kind;
  }
  return null;
}
