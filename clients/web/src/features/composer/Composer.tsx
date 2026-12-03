// PLACEHOLDER composer, to be replaced by work package A7: a text box that starts a turn,
// steers a running one where the `steer` capability allows, and interrupts. A7 replaces it
// with attachments, mentions and the pickers driven by capabilities.

import { type FormEvent, useState } from "react";
import { Button } from "../../common/components/Button";
import { inputClass } from "../../common/components/Field";
import { hasCapability, hasScope } from "../../common/hooks/capabilities";
import type { SessionFeatureProps } from "../../extensions/types";

export function Composer({ view, session, capabilities, call, scopes }: SessionFeatureProps) {
  const [text, setText] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const running = view.runningTurn !== null;
  const canSteer = hasCapability(capabilities, "steer");
  const canOperate = hasScope(scopes, "operate");

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    const prompt = text.trim();
    if (prompt === "" || busy) return;
    setBusy(true);
    setError(null);
    try {
      const input = [{ type: "text" as const, text: prompt }];
      if (running && canSteer) await call("turn/steer", { session_id: session.id, input });
      else await call("turn/start", { session_id: session.id, input });
      setText("");
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  if (!canOperate) {
    return <p className="px-4 py-3 text-sm text-muted">This connection can only read.</p>;
  }
  return (
    <form className="mx-auto flex max-w-3xl flex-col gap-2 px-4 py-3" onSubmit={submit}>
      <label htmlFor={`prompt-${session.id}`} className="sr-only">
        Prompt
      </label>
      <textarea
        id={`prompt-${session.id}`}
        rows={3}
        className={inputClass}
        placeholder={running && !canSteer ? "The agent is working…" : "Ask the agent"}
        value={text}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
            e.preventDefault();
            e.currentTarget.form?.requestSubmit();
          }
        }}
      />
      <div className="flex items-center justify-end gap-2">
        {error !== null ? (
          <p role="alert" className="mr-auto text-xs text-danger">
            {error}
          </p>
        ) : null}
        {running ? (
          <Button
            icon="stop"
            onClick={() => {
              call("turn/interrupt", { session_id: session.id }).catch((err: unknown) =>
                setError(err instanceof Error ? err.message : String(err)),
              );
            }}
          >
            Interrupt
          </Button>
        ) : null}
        <Button
          type="submit"
          variant="primary"
          icon="send"
          disabled={busy || text.trim() === "" || (running && !canSteer)}
        >
          {running && canSteer ? "Steer" : "Send"}
        </Button>
      </div>
    </form>
  );
}
