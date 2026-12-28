// CONTRACT: project/github_owners and project/create's github_owner are server
// extensions until the generated protocol includes them.
import { isRpcError } from "@agentcode/client";
import type { MachineId } from "@agentcode/protocol";
import { useEffect, useState } from "react";
import { SelectField } from "../../common/components/Field";
import { actionErrorMessage } from "../../common/hooks/action";
import { useConnectionInfo } from "../../common/hooks/app";
import type { ConnectionInfo } from "../../extensions/types";

interface Owners {
  readonly login: string;
  readonly organizations: readonly string[];
}

interface Answer {
  readonly info: ConnectionInfo;
  readonly attempt: number;
  readonly machineId: MachineId | null;
  readonly owners: Owners | null;
  readonly error: string | null;
  /** An empty string lets gh use the signed-in account, as on older servers. */
  readonly organization: string;
}

export function useGithubOwner(active: boolean, machineId: MachineId | null, busy: boolean) {
  const info = useConnectionInfo();
  const [answer, setAnswer] = useState<Answer | null>(null);
  const [attempt, setAttempt] = useState(0);
  useEffect(() => {
    setAnswer(null);
    if (!active || info === null) return;
    const controller = new AbortController();
    const { signal } = controller;
    const target = { info, machineId, attempt, organization: "" };
    info.client
      .callRaw("project/github_owners", machineId ? { machine_id: machineId } : {}, { signal })
      .then((result) => {
        if (signal.aborted) return;
        const owners = result as Owners;
        if (
          typeof owners?.login !== "string" ||
          !owners.login ||
          !Array.isArray(owners.organizations) ||
          owners.organizations.some((org) => typeof org !== "string" || !org)
        ) {
          throw new Error("The server returned an incomplete list.");
        }
        setAnswer({ ...target, owners, error: null });
      })
      .catch((error: unknown) => {
        if (signal.aborted) return;
        setAnswer({
          ...target,
          owners: null,
          error: isRpcError(error, "method_not_found") ? null : actionErrorMessage(error),
        });
      });
    return () => controller.abort();
  }, [active, info, machineId, attempt]);

  // Never send another machine's selection, even before the effect runs.
  const current =
    active && answer?.info === info && answer.machineId === machineId && answer.attempt === attempt
      ? answer
      : null;
  const loading = active && current === null;
  const owners = current?.owners;
  const organization = current?.organization ?? "";
  const field = active ? (
    <>
      <SelectField
        label="Repository owner"
        value={organization}
        hint={
          current && !owners && !current.error
            ? "Update the server on the selected computer to choose an organization."
            : undefined
        }
        disabled={busy || !owners}
        onChange={(e) => {
          if (current) setAnswer({ ...current, organization: e.target.value });
        }}
      >
        <option value="">
          {loading
            ? "Loading owners…"
            : owners
              ? `${owners.login} (personal)`
              : "Signed-in account"}
        </option>
        {owners && owners.organizations.length > 0 ? (
          <optgroup label="Organizations">
            {owners.organizations.map((org) => (
              <option key={org} value={org}>
                {org}
              </option>
            ))}
          </optgroup>
        ) : null}
      </SelectField>
      {current?.error ? (
        <p role="status" className="text-xs text-muted">
          Couldn’t load GitHub organizations. {current.error}{" "}
          <button
            type="button"
            className="text-accent underline"
            disabled={busy}
            onClick={() => setAttempt(attempt + 1)}
          >
            Retry
          </button>
        </p>
      ) : null}
    </>
  ) : null;
  return { loading, organization, field };
}
