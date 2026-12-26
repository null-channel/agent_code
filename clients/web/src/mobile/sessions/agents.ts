import type { AgentClient } from "@agentcode/client";
import type { AgentInfo, Project } from "@agentcode/protocol";
import { useEffect, useState } from "react";
import { describeError } from "../../features/composer/errors";

export function useSessionAgents(
  client: AgentClient,
  project: Project | undefined,
  serverAgents: readonly AgentInfo[],
) {
  const [retry, setRetry] = useState(0);
  const [result, setResult] = useState<{
    readonly key: string;
    readonly agents: readonly AgentInfo[] | null;
    readonly error: string | null;
  } | null>(null);
  const projectId = project?.id;
  const key = `${projectId ?? ""}/${project?.trusted === true}/${retry}`;

  useEffect(() => {
    // A server-wide availability or agent change can affect the project's list as well.
    void serverAgents;
    if (projectId === undefined) return;
    const controller = new AbortController();
    client.call("agent/list", { project_id: projectId }, { signal: controller.signal }).then(
      ({ agents }) => {
        if (!controller.signal.aborted) setResult({ key, agents: agents ?? [], error: null });
      },
      (error: unknown) => {
        if (!controller.signal.aborted) {
          setResult({ key, agents: null, error: describeError(error) });
        }
      },
    );
    return () => controller.abort();
  }, [client, projectId, key, serverAgents]);

  const latest = result?.key === key ? result : null;
  return {
    agents: latest?.agents ?? null,
    error: latest?.error ?? null,
    reload: () => setRetry((count) => count + 1),
  };
}
