// `driver/probe`: is Claude installed, which version, is it signed in, which models it offers.
//
// The version comes from `claude --version`. Sign-in state and models come from Claude's own
// startup handshake: the bridge starts Claude through the SDK with an input stream that never
// sends a prompt, reads the initialization answer and closes it again. No prompt is sent, so no
// model is called and nothing is spent; the session is not persisted. Of the account Claude
// reports, only "signed in" and "how it pays" are kept.

import { tmpdir } from "node:os";
import { isAbsolute } from "node:path";
import type { DriverProbeParams, ProbeReport } from "@agentcode/protocol";
import type { SDKUserMessage } from "@anthropic-ai/claude-agent-sdk";
import { claudeCapabilities, configOptions, toModelInfo } from "./config.js";
import { INSTALL_URL, type Installation } from "./install.js";
import { AsyncQueue } from "./queue.js";
import { accountState } from "./results.js";
import type { ClaudeSdk } from "./sdk.js";
import { allowedSources, parseSettings } from "./settings.js";
import { messageOf, withTimeout } from "./util.js";

/** What a probe needs. */
export interface ProbeDeps {
  sdk: () => Promise<ClaudeSdk>;
  install: Installation;
  /** How long the startup handshake may take. Default 30 s. */
  timeoutMs?: number;
}

/** The sentence shown when Claude is not signed in. */
export const SIGN_IN_MESSAGE =
  "Claude is installed but not signed in. Run `claude` in a terminal and sign in there.";

/** The sentence shown when no `claude` program is found. */
export function notInstalledMessage(explicit: string | undefined): string {
  return explicit === undefined
    ? `Claude is not installed: no \`claude\` program on PATH. Install it as described at ${INSTALL_URL}, or set \`path\` in the agent's settings.`
    : `Claude is not installed at ${explicit} (the agent's \`path\` setting). Install it as described at ${INSTALL_URL}.`;
}

/** The sentence for a working directory that is not an absolute path. */
export function relativeDirMessage(cwd: string): string {
  return `The working directory \`${cwd}\` is not an absolute path.`;
}

/** Probes Claude. Never throws: problems are in the report. */
export async function probeClaude(
  params: DriverProbeParams,
  deps: ProbeDeps,
): Promise<ProbeReport> {
  let settings: ReturnType<typeof parseSettings>;
  try {
    settings = parseSettings(params.agent_settings);
  } catch (err) {
    return {
      installed: false,
      models: [],
      config: [],
      message: `Invalid agent settings: ${messageOf(err)}`,
    };
  }
  // The directory the server names (a project's root), so a relative `path` means what it will
  // in a session there; else the temporary directory, as before.
  const cwd = params.cwd;
  if (cwd !== undefined && !isAbsolute(cwd)) {
    // Relative to the bridge's own directory: never used.
    return { installed: false, models: [], config: [], message: relativeDirMessage(cwd) };
  }
  const executable = await deps.install.locate(settings.path, cwd);
  if (executable === undefined) {
    return {
      installed: false,
      models: [],
      config: [],
      message: notInstalledMessage(settings.path),
    };
  }
  const report: ProbeReport = { installed: true, models: [], config: configOptions([], undefined) };
  const version = await deps.install.version(executable, cwd);
  if (version !== undefined) report.version = version;

  const input = new AsyncQueue<SDKUserMessage>();
  const abort = new AbortController();
  let query: ReturnType<ClaudeSdk["query"]> | undefined;
  try {
    const sdk = await deps.sdk();
    const options: Parameters<ClaudeSdk["query"]>[0]["options"] = {
      cwd: cwd ?? tmpdir(),
      pathToClaudeCodeExecutable: executable,
      persistSession: false,
      abortController: abort,
      // A probe is never trusted, whatever directory it runs in (the project's root, whose files
      // come with the repository, or the temporary directory, which any local user can write
      // to): the user's own settings only, and no MCP servers.
      settingSources: allowedSources(settings.settingSources, false),
      strictMcpConfig: true,
    };
    query = sdk.query({ prompt: input, options });
    const init = await withTimeout(query.initializationResult(), deps.timeoutMs ?? 30_000);
    const { authenticated, billing } = accountState(init.account);
    if (authenticated !== undefined) report.authenticated = authenticated;
    if (billing !== undefined) report.billing = billing;
    if (authenticated === false) report.message = SIGN_IN_MESSAGE;
    report.models = init.models.map(toModelInfo);
    const model = report.models.find((m) => m.default)?.id;
    report.capabilities = claudeCapabilities({
      models: init.models,
      commands: init.commands,
      model,
      fileCheckpointing: settings.fileCheckpointing,
    });
    report.config = report.capabilities.config;
  } catch (err) {
    report.message = `Claude did not start: ${messageOf(err)}`;
  } finally {
    input.close();
    try {
      query?.close();
    } catch {
      // Already gone.
    }
    abort.abort();
  }
  return report;
}
