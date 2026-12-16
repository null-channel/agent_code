// The Claude driver: probe and open, built on the driver SDK. One bridge process serves every
// Claude session the host opens.
//
// Rules this driver keeps (architecture.md section 11, O1): it runs the `claude` the user
// installed (on PATH, or the agent's `path` setting) and never ships or patches it; it has no
// login flow; it never reads, copies, logs or forwards Claude's credentials and accepts no
// setting that carries one; it passes its environment through untouched (it sets no `env` on
// the SDK, so Claude inherits it) and restricts no way of signing in; it never switches
// accounts; the agent is shown as "Claude".

import { randomUUID } from "node:crypto";
import { isAbsolute } from "node:path";
import {
  type Driver,
  DriverError,
  type Logger,
  type OpenedSession,
  type SessionEmitter,
} from "@agentcode/driver-sdk";
import type { DriverOpenParams } from "@agentcode/protocol";
import { type Installation, systemInstallation } from "./install.js";
import { notInstalledMessage, probeClaude, relativeDirMessage } from "./probe.js";
import { supportsVerbatimPrompts } from "./questions.js";
import { type ClaudeSdk, loadClaudeSdk } from "./sdk.js";
import { ClaudeSession } from "./session.js";
import { parseSettings } from "./settings.js";
import { decodeToken } from "./token.js";

/** The bridge's own version. */
export const BRIDGE_VERSION = "0.1.0";

/** Replaceable parts, for tests. Everything defaults to the real thing. */
export interface ClaudeDriverOptions {
  /** Loads the SDK. Default: the installed @anthropic-ai/claude-agent-sdk. */
  loadSdk?: () => Promise<ClaudeSdk>;
  /** Finds `claude` and its version. */
  install?: Installation;
  /** Diagnostics (stderr by default). */
  log?: Logger;
  /** New uuids. */
  newId?: () => string;
  /** How long Claude may take to start, in ms. */
  startTimeoutMs?: number;
  /** How long to wait for Claude's result after an interrupt, in ms. */
  interruptGraceMs?: number;
  /** How long a probe's startup handshake may take, in ms. */
  probeTimeoutMs?: number;
  /** Pauses between looks for Claude Code's session title, in ms (see ./title.ts). */
  titleDelaysMs?: readonly number[];
}

/** Creates the Claude driver. */
export function createClaudeDriver(options: ClaudeDriverOptions = {}): Driver {
  const install = options.install ?? systemInstallation;
  const log = options.log ?? ((m: string) => process.stderr.write(`${m}\n`));
  const newId = options.newId ?? randomUUID;
  let sdk: Promise<ClaudeSdk> | undefined;
  const loadSdk = (): Promise<ClaudeSdk> => {
    sdk ??= (options.loadSdk ?? loadClaudeSdk)();
    return sdk;
  };

  return {
    descriptor: { kind: "claude", name: "Claude", version: BRIDGE_VERSION },

    probe(params) {
      const deps = { sdk: loadSdk, install, ...optional("timeoutMs", options.probeTimeoutMs) };
      return probeClaude(params, deps);
    },

    async open(params: DriverOpenParams, events: SessionEmitter): Promise<OpenedSession> {
      const settings = parseSettings(params.agent_settings);
      if (!isAbsolute(params.cwd)) {
        throw new DriverError("invalid_params", relativeDirMessage(params.cwd));
      }
      // A relative `path` means a file in the session's directory, as in a probe given it.
      const executable = await install.locate(settings.path, params.cwd);
      if (executable === undefined) {
        throw new DriverError("not_installed", notInstalledMessage(settings.path));
      }
      if (params.config?.permission_mode === "questions") {
        // Earlier versions ignore verbatimPrompts and can expand @file references.
        const version = await install.version(executable, params.cwd);
        if (!supportsVerbatimPrompts(version)) {
          throw new DriverError(
            "invalid_state",
            "Questions requires Claude Code 2.1.248 or newer.",
          );
        }
      }
      const claude = await loadSdk();
      let sessionId: string;
      let resume = false;
      if (params.resume !== undefined) {
        sessionId = decodeToken(params.resume);
        // A session that never ran a turn has no transcript yet: start it fresh under its id.
        const info = await claude
          .getSessionInfo(sessionId, { dir: params.cwd })
          .catch(() => "unknown");
        resume = info !== undefined;
      } else {
        sessionId = newId();
      }
      const opened = await ClaudeSession.open(
        params,
        events,
        {
          sdk: claude,
          executable,
          settings,
          log,
          newId,
          ...optional("startTimeoutMs", options.startTimeoutMs),
          ...optional("interruptGraceMs", options.interruptGraceMs),
          ...(options.titleDelaysMs === undefined ? {} : { titleDelaysMs: options.titleDelaysMs }),
        },
        { sessionId, resume },
      );
      return {
        result: {
          capabilities: opened.capabilities,
          config: opened.config,
          resume_token: opened.session.resumeToken,
        },
        session: opened.session,
      };
    },
  };
}

function optional<K extends string>(key: K, value: number | undefined): { [P in K]?: number } {
  return value === undefined ? {} : ({ [key]: value } as { [P in K]?: number });
}
