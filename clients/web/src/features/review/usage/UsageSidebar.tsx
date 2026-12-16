import { IconButton } from "../../../common/components/Button";
import type { SettingsPageProps } from "../../../extensions/types";
import { connectionKey, useLoad } from "../shared/load";
import { LoadState, Muted, UsageList } from "../shared/ui";
import { boundsOf } from "./period";

export function UsageSidebar({ connection }: SettingsPageProps) {
  const [summary, reload] = useLoad(connectionKey(connection), async () => {
    if (!connection) throw new Error("Not connected.");
    const r = await connection.call("usage/summary", {
      group_by: "day",
      ...boundsOf("7d", "", "", Date.now()),
    });
    return r.total;
  });
  return (
    <div className="flex flex-col gap-3 px-4">
      <div className="flex items-center justify-between">
        <h3 className="text-sm font-medium">Last 7 days</h3>
        <IconButton
          label="Refresh usage"
          icon="refresh"
          size="sm"
          onClick={reload}
          disabled={!connection || summary.state === "loading"}
        />
      </div>
      <LoadState loaded={summary} what="usage" />
      {summary.state === "idle" && <Muted>Not connected.</Muted>}
      {summary.state === "ok" && (
        <UsageList
          label="Usage over the last 7 days"
          usage={summary.value.usage}
          turns={summary.value.turns}
        />
      )}
    </div>
  );
}
