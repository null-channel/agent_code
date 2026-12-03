// The walk's project: a small git repository in the sandbox, with its own configuration
// (`.agentcode/config.toml`: an agent and a permission rule), so the trust dialog has
// something to show.

import { execFileSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";

export const PROJECT_AGENT = "helper";

export const PROJECT_CONFIG = `[agents.${PROJECT_AGENT}]
driver = "mock"
script = "plain"

[permissions]
rules = [{ action = "execute", resource = "cargo test*", effect = "allow" }]
`;

/** Creates the project under `parent` with `env` (the sandbox's), returning its path. */
export function makeProject(parent: string, env: Record<string, string>): string {
  const root = join(parent, "walk-project");
  mkdirSync(join(root, ".agentcode"), { recursive: true });
  mkdirSync(join(root, "src"), { recursive: true });
  writeFileSync(join(root, "src", "main.rs"), 'fn main() {\n    println!("hello");\n}\n');
  writeFileSync(join(root, "README.md"), "# walk project\n");
  writeFileSync(join(root, ".agentcode", "config.toml"), PROJECT_CONFIG);
  const git = (...args: string[]) =>
    execFileSync(
      "git",
      ["-c", "user.name=walk", "-c", "user.email=walk@example.invalid", ...args],
      { cwd: root, env, stdio: "ignore" },
    );
  git("init", "-q");
  git("add", "-A");
  git("commit", "-qm", "start");
  return root;
}
