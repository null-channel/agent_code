// The session's six usage numbers as a strip along the bottom, under the prompt box, which
// the person can hide. The choice is kept in this browser. Until there is one, the strip is
// open on a large window and closed on a phone or a short window, where the conversation
// needs the room.

import type { Usage } from "@agentcode/protocol";
import { useId, useState } from "react";
import { Tooltip } from "../../common/components/Tooltip";
import { NARROW_SCREEN, SHORT_SCREEN, useMediaQuery } from "../../common/hooks/media";
import { Icon } from "../../common/icons/icons";
import { UsageSummary } from "./UsageSummary";

const STORAGE_KEY = "agentcode.web.session.usage.v1";

type Choice = "shown" | "hidden";

function loadChoice(): Choice | null {
  try {
    const stored = window.localStorage.getItem(STORAGE_KEY);
    return stored === "shown" || stored === "hidden" ? stored : null;
  } catch {
    return null;
  }
}

function saveChoice(choice: Choice): void {
  try {
    window.localStorage.setItem(STORAGE_KEY, choice);
  } catch {
    // Not kept; the choice still holds for this page.
  }
}

export function UsageStrip({
  usage,
  turns,
  inline = false,
}: {
  /** Session totals (members may be absent: not reported). */
  readonly usage: Usage | null;
  /** How many turns the session has had. */
  readonly turns: number;
  /** Drawn in the bottom line of the Vim keys: one line, no border of its own. */
  readonly inline?: boolean;
}) {
  const numbersId = useId();
  const compact = useMediaQuery(`${NARROW_SCREEN}, ${SHORT_SCREEN}`);
  const [choice, setChoice] = useState<Choice | null>(loadChoice);
  const open = choice === null ? !compact : choice === "shown";

  const toggle = () => {
    const next: Choice = open ? "hidden" : "shown";
    setChoice(next);
    saveChoice(next);
  };

  return (
    <footer
      className={
        inline
          ? "flex min-w-0 items-center gap-x-3"
          : "flex shrink-0 items-start gap-x-4 border-t border-line bg-surface px-4 py-1"
      }
      data-testid="session-usage"
    >
      <Tooltip
        text={open ? "Hide the usage numbers" : "Show the usage numbers"}
        className="inline-flex shrink-0"
        align="start"
      >
        <button
          type="button"
          className="inline-flex shrink-0 items-center gap-1 rounded py-0.5 text-xs text-muted hover:text-fg focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent"
          aria-expanded={open}
          aria-controls={open ? numbersId : undefined}
          onClick={toggle}
        >
          <Icon name={open ? "chevronDown" : "chevronRight"} size={12} />
          Usage
        </button>
      </Tooltip>
      {open ? (
        <div id={numbersId} className={inline ? "min-w-0" : "min-w-0 flex-1 py-0.5"}>
          <UsageSummary usage={usage} turns={turns} inline={inline} />
        </div>
      ) : null}
    </footer>
  );
}
