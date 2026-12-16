import type { ReactNode } from "react";
import { Button, cx, Icon, type IconName, Revealed } from "../../common";
import { ActionFields, ArchiveFields, ConditionFields, TriggerFields } from "./Fields";
import { errors, type Hook, type Policy, policies } from "./model";

export type Stage = "trigger" | "condition" | "action";

const styles = {
  trigger: "bg-accent/10 text-accent",
  condition: "bg-warn/10 text-warn",
  action: "bg-ok/10 text-ok",
};

function Node({
  stage,
  icon,
  label,
  summary,
  selected,
  invalid,
  edit,
}: {
  stage: Stage;
  icon: IconName;
  label: string;
  summary: string;
  selected?: boolean;
  invalid?: boolean;
  edit?: () => void;
}) {
  const classes = cx(
    "relative flex min-w-0 flex-1 flex-col justify-center gap-2 rounded-lg border bg-surface p-3 text-left shadow-sm",
    selected ? "border-accent ring-2 ring-accent/15" : "border-line",
    edit &&
      "cursor-pointer hover:border-accent focus-visible:outline-2 focus-visible:outline-accent",
  );
  const content = (
    <>
      <span className="flex items-center gap-2 text-xs font-medium text-muted">
        <span className={cx("rounded-md p-1.5", styles[stage])}>
          <Icon name={icon} />
        </span>
        {label}
        {invalid ? (
          <Icon className="ml-auto text-warn" name="alert" label="Needs attention" />
        ) : (
          edit && <Icon className="ml-auto" name="edit" size={13} />
        )}
      </span>
      <span className="block w-full truncate text-sm font-medium" title={summary}>
        <Revealed text={summary} exact />
      </span>
    </>
  );
  return edit ? (
    <button type="button" aria-expanded={selected} onClick={edit} className={classes}>
      {content}
    </button>
  ) : (
    <div className={classes}>{content}</div>
  );
}

function Arrow() {
  return (
    <div
      aria-hidden="true"
      className="flex h-6 flex-col items-center justify-center self-center text-muted @xl:h-auto @xl:w-10 @xl:flex-row"
    >
      <div className="w-px flex-1 bg-muted/60 @xl:h-px @xl:w-auto" />
      <Icon
        name="chevronRight"
        className="-mt-2 rotate-90 @xl:mt-0 @xl:-ml-2 @xl:rotate-0"
        size={14}
      />
    </div>
  );
}

function Diagram({ children }: { children: ReactNode }) {
  return (
    <div
      className="flex flex-col rounded-lg border border-line bg-bg p-4 @xl:flex-row @xl:p-6"
      style={{
        backgroundImage: "radial-gradient(var(--ac-line) 1px, transparent 1px)",
        backgroundSize: "16px 16px",
      }}
    >
      {children}
    </div>
  );
}

function Inspector({
  children,
  issue,
  next,
  close,
}: {
  children: ReactNode;
  issue?: string | null;
  next?: { label: string; open: () => void } | undefined;
  close: () => void;
}) {
  return (
    <div className="mt-2 rounded-lg border border-line bg-surface p-4 text-sm">
      {children}
      <div className="mt-4 flex flex-wrap items-center justify-end gap-2 border-t border-line pt-3">
        {issue && (
          <p className="mr-auto text-xs text-warn" role="status">
            {issue}
          </p>
        )}
        <Button size="sm" variant={next ? "ghost" : "secondary"} onClick={close}>
          Done
        </Button>
        {next && (
          <Button size="sm" variant="primary" onClick={next.open}>
            {next.label}
            <Icon name="chevronRight" size={14} />
          </Button>
        )}
      </div>
    </div>
  );
}

export function ArchiveFlow({
  archive,
  change,
  open,
  toggle,
}: {
  archive: Policy;
  change: (value: Policy) => void;
  open: boolean;
  toggle: () => void;
}) {
  return (
    <section aria-label="Archive after push">
      <div className="mb-2 flex h-7 items-center gap-2">
        <h2 className="text-sm font-semibold">Archive after push</h2>
        <span className="rounded border border-line px-1.5 text-xs text-muted">Built-in</span>
      </div>
      <Diagram>
        <Node stage="trigger" label="Event" icon="send" summary="Successful push" />
        <Arrow />
        <Node
          stage="condition"
          label="Archive when"
          icon="settings"
          summary={policies[archive]}
          selected={open}
          edit={toggle}
        />
        <Arrow />
        <Node
          stage="action"
          label="Action"
          icon="archive"
          summary={archive === "never" ? "Keep session open" : "Archive session"}
        />
      </Diagram>
      {open && (
        <Inspector close={toggle}>
          <ArchiveFields value={archive} change={change} />
        </Inspector>
      )}
    </section>
  );
}

export function HookFlow({
  hook,
  change,
  stage,
  select,
}: {
  hook: Hook;
  change: (value: Hook) => void;
  stage: Stage | null;
  select: (stage: Stage | null) => void;
}) {
  const issues = errors(hook);
  const node = (s: Stage) => ({
    stage: s,
    selected: stage === s,
    invalid: issues[s] !== null,
    edit: () => select(stage === s ? null : s),
  });
  const [first, ...others] = hook.when;
  const conditions = first
    ? `${first.pointer} = ${first.kind === "string" ? JSON.stringify(first.value) : first.value}${others.length ? ` +${others.length}` : ""}`
    : "No conditions";
  const trigger = hook.on.includes("*") ? "All events" : hook.on.join(" or ");
  return (
    <>
      <Diagram>
        <Node
          {...node("trigger")}
          label="Events"
          icon="refresh"
          summary={trigger || "Choose events"}
        />
        <Arrow />
        <Node {...node("condition")} label="Conditions" icon="settings" summary={conditions} />
        <Arrow />
        <Node
          {...node("action")}
          label="Run command"
          icon="execute"
          summary={hook.command[0] || "Set executable"}
        />
      </Diagram>
      {stage && (
        <Inspector
          issue={issues[stage]}
          close={() => select(null)}
          next={
            stage === "trigger"
              ? { label: "Conditions", open: () => select("condition") }
              : stage === "condition"
                ? { label: "Run command", open: () => select("action") }
                : undefined
          }
        >
          {stage === "trigger" && <TriggerFields hook={hook} change={change} />}
          {stage === "condition" && <ConditionFields hook={hook} change={change} />}
          {stage === "action" && <ActionFields hook={hook} change={change} />}
        </Inspector>
      )}
    </>
  );
}
