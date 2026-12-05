// The feature's app-wide `:` commands, mounted once on every route (`Feature.global`):
// `:usage [period] [by grouping]` (it replaces the engine's plain `:usage`) and
// `:telemetry [part]`. Each leaves its request for the page and goes there; the page does
// the rest, so `:telemetry on` asks exactly as the page's own button does.

import type { UsageGroupBy } from "@agentcode/protocol";
import { navigate, pathOf } from "../../common";
import { useKeys } from "../../common/hooks/keys";
import { SETTINGS_PAGE_KEYS, USAGE_KEYS } from "./keys";
import { type TelemetryRequest, telemetryRequests, usageRequests } from "./shared/requests";
import { PERIOD_PRESETS, type PeriodPreset } from "./usage/period";

const PERIODS: readonly PeriodPreset[] = PERIOD_PRESETS.map(([p]) => p).filter(
  (p) => p !== "custom",
);
const GROUPS: readonly UsageGroupBy[] = ["day", "agent", "model", "project", "session"];
const PARTS: readonly TelemetryRequest["part"][] = ["status", "preview", "log", "on", "off"];

/** `[period] [by] [grouping]`, in any order; an error message for anything else. */
export function parseUsage(
  argv: readonly string[],
): { preset?: PeriodPreset; groupBy?: UsageGroupBy } | string {
  const out: { preset?: PeriodPreset; groupBy?: UsageGroupBy } = {};
  for (const word of argv) {
    if (word === "by") continue;
    const preset = PERIODS.find((p) => p === word);
    const group = GROUPS.find((g) => g === word);
    if (preset !== undefined) out.preset = preset;
    else if (group !== undefined) out.groupBy = group;
    else return `Not a period or grouping: ${word}`;
  }
  return out;
}

/** Candidates for the last word of `:usage`. */
export function completeUsage(argv: readonly string[]): readonly string[] {
  const before = argv.slice(0, -1);
  if (before.at(-1) === "by") return GROUPS;
  if (before.some((w) => GROUPS.some((g) => g === w))) return [];
  if (before.length === 0) return [...PERIODS, "by"];
  return ["by"];
}

export function ReviewCommands() {
  useKeys(USAGE_KEYS, {
    commands: {
      usage: {
        run: ({ argv, say }) => {
          const parsed = parseUsage(argv);
          if (typeof parsed === "string") {
            say(parsed, { error: true });
            return;
          }
          usageRequests.ask(parsed);
          navigate("/usage");
        },
        complete: completeUsage,
      },
    },
  });
  useKeys(SETTINGS_PAGE_KEYS, {
    commands: {
      telemetry: {
        run: ({ argv, say }) => {
          const word = argv[0] ?? "status";
          const part = PARTS.find((p) => p === word);
          if (part === undefined || argv.length > 1) {
            say(`Not a part of telemetry: ${argv.join(" ")}`, { error: true });
            return;
          }
          telemetryRequests.ask({ part });
          navigate(pathOf("settings", "telemetry"));
        },
        complete: (argv) => (argv.length === 1 ? PARTS : []),
      },
    },
  });
  return null;
}
