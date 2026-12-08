// Settings > Computers: the other computers this server keeps a connection to
// (`machine/*`), how each is doing, "Try again" for one that is not connected, removing one
// (asked first), and adding one by its SSH host, with its name and the program's path there
// behind a disclosure. Adding and removing need the `admin` scope; without it they are not
// offered. The page is listed only when the server relays other computers
// (`capabilities.machines`); elsewhere its address says it is not available, in one line.
// Each control sits in a row for the Vim keys (`ControlRow`).

import type { Machine, MachineId } from "@agentcode/protocol";
import { type FormEvent, useId, useState } from "react";
import { Button } from "../../common/components/Button";
import { ControlRow } from "../../common/components/ControlRow";
import { cx } from "../../common/components/cx";
import { Dialog } from "../../common/components/Dialog";
import { TextField } from "../../common/components/Field";
import { useAction } from "../../common/hooks/action";
import { useServerView } from "../../common/hooks/app";
import { hasScope } from "../../common/hooks/capabilities";
import { activateAttrs } from "../../common/hooks/keys";
import { Icon } from "../../common/icons/icons";
import type { ConnectionInfo, SettingsPage, SettingsPageProps } from "../../extensions/types";

/** Whether the connection's server relays other computers. */
export function relaysComputers(connection: ConnectionInfo | null): boolean {
  return connection?.server.capabilities.machines === true;
}

/** How a computer is doing, in a few words. */
export function computerStatus(machine: Pick<Machine, "status" | "detail">): string {
  switch (machine.status) {
    case "connected":
      return "Connected";
    case "connecting":
      return "Connecting…";
    default: {
      const detail = machine.detail?.trim();
      return detail ? `Not connected: ${detail}` : "Not connected";
    }
  }
}

/** The host a computer is reached at, as typed when it was added. */
export function computerHost(machine: Pick<Machine, "target">): string {
  return machine.target.ssh?.host ?? "";
}

function ComputersPage({ connection }: SettingsPageProps) {
  const view = useServerView();
  const [removing, setRemoving] = useState<Machine | null>(null);
  if (!relaysComputers(connection)) {
    return (
      <p className="text-sm text-muted" data-testid="computers-unavailable">
        This server does not connect to other computers.
      </p>
    );
  }
  const admin = hasScope(connection?.scopes, "admin");
  const operate = admin || hasScope(connection?.scopes, "operate");
  return (
    <div className="flex flex-col gap-4">
      <ul
        className="flex flex-col divide-y divide-line rounded-md border border-line"
        aria-label="Computers"
        data-testid="computers"
      >
        {view.machines.map((m) => (
          <ComputerRow
            key={m.id}
            machine={m}
            connection={connection}
            canRetry={operate}
            canRemove={admin}
            onRemove={() => setRemoving(m)}
          />
        ))}
        {view.machines.length === 0 ? (
          <li className="p-3 text-sm text-muted">No other computers yet.</li>
        ) : null}
      </ul>
      {admin && connection !== null ? <AddComputer connection={connection} /> : null}
      {connection !== null ? (
        <RemoveComputerDialog
          machine={removing}
          connection={connection}
          onClose={() => setRemoving(null)}
        />
      ) : null}
    </div>
  );
}

function ComputerRow({
  machine,
  connection,
  canRetry,
  canRemove,
  onRemove,
}: {
  readonly machine: Machine;
  readonly connection: ConnectionInfo | null;
  readonly canRetry: boolean;
  readonly canRemove: boolean;
  readonly onRemove: () => void;
}) {
  const retry = useAction();
  const host = computerHost(machine);
  const status = computerStatus(machine);
  return (
    <li
      className="flex flex-wrap items-center gap-2 p-3"
      data-testid="computer"
      data-machine-id={machine.id}
      data-status={machine.status}
    >
      <div className="min-w-0 flex-1">
        <p className="truncate text-sm font-medium">{machine.name}</p>
        {host !== "" && host !== machine.name ? (
          <p className="truncate font-mono text-xs text-muted">{host}</p>
        ) : null}
        <p
          className={cx(
            "text-xs break-words",
            machine.status === "connected"
              ? "text-ok"
              : machine.status === "disconnected"
                ? "text-danger"
                : "text-muted",
          )}
          data-testid="computer-status"
        >
          {status}
        </p>
        {retry.error !== null ? (
          <p role="alert" className="text-xs text-danger">
            {retry.error}
          </p>
        ) : null}
      </div>
      {canRetry && machine.status === "disconnected" && connection !== null ? (
        <ControlRow id={`retry:${machine.id}`} copy={machine.name}>
          <Button
            size="sm"
            disabled={retry.busy}
            onClick={() =>
              void retry.run(() =>
                connection.call("machine/connect", { machine_id: machine.id as MachineId }),
              )
            }
          >
            Try again
          </Button>
        </ControlRow>
      ) : null}
      {canRemove ? (
        <ControlRow id={`remove:${machine.id}`} copy={machine.name}>
          <Button size="sm" variant="ghost" onClick={onRemove}>
            Remove
          </Button>
        </ControlRow>
      ) : null}
    </li>
  );
}

/** Adding a computer: its SSH host; its name and the program's path behind "More". */
function AddComputer({ connection }: { readonly connection: ConnectionInfo }) {
  const [host, setHost] = useState("");
  const [name, setName] = useState("");
  const [command, setCommand] = useState("");
  const [more, setMore] = useState(false);
  const [missing, setMissing] = useState(false);
  const add = useAction();
  const moreId = useId();

  const onSubmit = async (e: FormEvent) => {
    e.preventDefault();
    const h = host.trim();
    if (h === "") {
      setMissing(true);
      return;
    }
    setMissing(false);
    const n = name.trim();
    const c = command.trim();
    const ok = await add.run(() =>
      connection.call("machine/add", {
        ssh: { host: h, ...(c !== "" ? { command: c } : {}) },
        ...(n !== "" ? { name: n } : {}),
      }),
    );
    if (ok) {
      setHost("");
      setName("");
      setCommand("");
    }
  };

  const error = missing ? "Enter the computer's SSH host." : add.error;
  return (
    <form
      className="flex flex-col gap-3"
      aria-label="Add a computer"
      data-testid="add-computer"
      onSubmit={onSubmit}
    >
      <ControlRow id="computer-host">
        <TextField
          label="SSH host"
          placeholder="user@host"
          value={host}
          spellCheck={false}
          autoCapitalize="off"
          autoCorrect="off"
          onChange={(e) => {
            setHost(e.target.value);
            setMissing(false);
          }}
          error={error}
        />
      </ControlRow>
      <ControlRow id="computer-more">
        <button
          {...activateAttrs}
          type="button"
          className="inline-flex items-center gap-1 text-sm text-muted hover:text-fg"
          aria-expanded={more}
          aria-controls={moreId}
          onClick={() => setMore(!more)}
        >
          <Icon name={more ? "chevronDown" : "chevronRight"} size={12} />
          More
        </button>
      </ControlRow>
      <div id={moreId} hidden={!more} className="flex flex-col gap-3">
        {more ? (
          <>
            <ControlRow id="computer-name">
              <TextField
                label="Name"
                placeholder={host.trim() || "The host"}
                value={name}
                onChange={(e) => setName(e.target.value)}
              />
            </ControlRow>
            <ControlRow id="computer-command">
              <TextField
                label="Program on that computer"
                placeholder="agentcode"
                value={command}
                spellCheck={false}
                autoCapitalize="off"
                autoCorrect="off"
                onChange={(e) => setCommand(e.target.value)}
              />
            </ControlRow>
          </>
        ) : null}
      </div>
      <ControlRow id="add-computer">
        <Button variant="primary" icon="plus" type="submit" disabled={add.busy}>
          {add.busy ? "Adding…" : "Add computer"}
        </Button>
      </ControlRow>
    </form>
  );
}

/** Asks before a computer is removed. Cancel has the focus. */
function RemoveComputerDialog({
  machine,
  connection,
  onClose,
}: {
  readonly machine: Machine | null;
  readonly connection: ConnectionInfo;
  readonly onClose: () => void;
}) {
  const remove = useAction();
  const confirm = async () => {
    if (machine === null) return;
    const ok = await remove.run(() =>
      connection.call("machine/remove", { machine_id: machine.id as MachineId }),
    );
    if (ok) onClose();
  };
  return (
    <Dialog
      open={machine !== null}
      onClose={() => {
        remove.clear();
        onClose();
      }}
      title="Remove this computer?"
      footer={
        <>
          <Button data-autofocus="" onClick={onClose}>
            Cancel
          </Button>
          <Button variant="danger" disabled={remove.busy} onClick={() => void confirm()}>
            {remove.busy ? "Removing…" : "Remove"}
          </Button>
        </>
      }
    >
      {machine !== null ? (
        <div className="flex flex-col gap-2 text-sm">
          <p>
            Its projects and sessions leave the list here. Nothing on{" "}
            <strong>{machine.name}</strong> changes.
          </p>
          {remove.error !== null ? (
            <p role="alert" className="text-xs text-danger">
              {remove.error}
            </p>
          ) : null}
        </div>
      ) : null}
    </Dialog>
  );
}

export const COMPUTERS_PAGE: SettingsPage = {
  id: "computers",
  title: "Computers",
  order: 5,
  visible: ({ connection }) => relaysComputers(connection),
  component: ComputersPage,
};
