// Adding a server, or changing a known server's token: a URL and either a token or a
// one-time pairing code (redeemed for a token). The server is checked before it is saved,
// so a refused token or code is reported here.

import { type FormEvent, useEffect, useRef, useState } from "react";
import { Button } from "../../common/components/Button";
import { Dialog } from "../../common/components/Dialog";
import { TextField } from "../../common/components/Field";
import { useApp } from "../../common/hooks/app";
import { useWording } from "../../common/host";
import { checkServer } from "./connection";
import { PAGE_SERVER_ID, type SavedServer } from "./servers";

type AuthMode = "token" | "pairing" | "none";

export interface ServerDialogProps {
  readonly open: boolean;
  readonly onClose: () => void;
  /** A known server to edit; absent to add a new one. */
  readonly server?: SavedServer | null;
}

export function ServerDialog({ open, onClose, server }: ServerDialogProps) {
  // Remount the form on each open so it starts clean.
  if (!open) return null;
  return <ServerForm onClose={onClose} server={server ?? null} />;
}

function ServerForm({ onClose, server }: { onClose: () => void; server: SavedServer | null }) {
  const { servers, connection } = useApp();
  const wording = useWording();
  const editing = server !== null;
  const [name, setName] = useState(server?.name ?? "");
  const [url, setUrl] = useState(server?.url ?? "");
  const [chosenMode, setMode] = useState<AuthMode>("token");
  // An address the embedding application reaches itself needs no token.
  const typed = servers.normalise(url);
  const tokenless = typed !== null && !servers.needsToken(typed);
  const mode: AuthMode = tokenless ? "none" : chosenMode;
  const [token, setToken] = useState("");
  const [code, setCode] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [urlError, setUrlError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  // Aborted when the dialog closes, so a check still running neither saves nor reconnects.
  const abort = useRef<AbortController | null>(null);
  useEffect(() => () => abort.current?.abort(), []);
  // Editing a server with a saved token: an empty token field keeps that token.
  const keptToken = mode === "token" && token.trim() === "" ? server?.token : undefined;

  const save = (wsUrl: string, newToken: string | undefined, serverName: string | undefined) => {
    const finalName = name.trim() || serverName || hostOf(wsUrl);
    if (server !== null) {
      servers.update(server.id, { name: finalName, url: wsUrl, token: newToken });
      servers.setCurrent(server.id);
      // The same key (an unchanged token) does not restart the client by itself.
      connection.retry();
    } else {
      servers.add({ name: finalName, url: wsUrl, ...(newToken ? { token: newToken } : {}) });
    }
    onClose();
  };

  const parse = (): string | null => {
    const wsUrl = servers.normalise(url);
    setUrlError(
      wsUrl === null
        ? `Enter a ws://, wss://, http:// or https:// address, without a token${servers.addressHint !== undefined ? `, or ${servers.addressHint}` : ""}.`
        : null,
    );
    return wsUrl;
  };

  const onSubmit = async (e: FormEvent) => {
    e.preventDefault();
    setError(null);
    const wsUrl = parse();
    if (wsUrl === null) return;
    if (mode === "pairing" && code.trim() === "") {
      setError("Enter the pairing code shown by `agentcode pair` or another client.");
      return;
    }
    setBusy(true);
    abort.current?.abort();
    const controller = new AbortController();
    abort.current = controller;
    try {
      const auth =
        mode === "token"
          ? { token: keptToken ?? token.trim() }
          : mode === "pairing"
            ? { pairingCode: code.trim() }
            : {};
      const checked = await checkServer(
        wsUrl,
        auth,
        connection.connectorFor,
        connection.clientInfo,
        undefined,
        controller.signal,
      );
      if (controller.signal.aborted) return;
      save(wsUrl, checked.token, checked.serverName);
    } catch (err) {
      if (controller.signal.aborted) return;
      setError(`The server refused or could not be reached: ${errorText(err)}`);
    } finally {
      if (!controller.signal.aborted) setBusy(false);
    }
  };

  const saveUnchecked = () => {
    const wsUrl = parse();
    if (wsUrl === null) return;
    save(
      wsUrl,
      mode === "token" ? (keptToken ?? (token.trim() || undefined)) : undefined,
      undefined,
    );
  };

  const formId = "server-dialog-form";
  return (
    <Dialog
      open
      onClose={onClose}
      title={editing ? `Connect to ${server.name}` : "Add a server"}
      description={wording.tokenStorage}
      footer={
        <>
          {mode === "token" ? (
            <Button variant="ghost" onClick={saveUnchecked} disabled={busy}>
              Save without checking
            </Button>
          ) : null}
          <Button variant="secondary" onClick={onClose}>
            Cancel
          </Button>
          <Button variant="primary" type="submit" form={formId} disabled={busy}>
            {busy ? "Connecting…" : "Connect"}
          </Button>
        </>
      }
    >
      <form id={formId} className="flex flex-col gap-3" onSubmit={onSubmit} noValidate>
        <TextField
          label="Server address"
          placeholder="wss://devbox.example:7433"
          value={url}
          onChange={(e) => setUrl(e.target.value)}
          error={urlError}
          hint={servers.addressHint !== undefined ? `Also: ${servers.addressHint}` : undefined}
          disabled={server?.id === PAGE_SERVER_ID}
          autoComplete="url"
          inputMode="url"
          spellCheck={false}
          required
        />
        <TextField
          label="Name"
          placeholder="Optional"
          value={name}
          onChange={(e) => setName(e.target.value)}
        />
        {tokenless ? (
          <p className="text-sm text-muted" data-testid="server-tokenless">
            This server is reached by the application itself and needs no token.
          </p>
        ) : null}
        <fieldset className="flex flex-col gap-1.5" hidden={tokenless}>
          <legend className="mb-1 text-sm font-medium">Sign in with</legend>
          <div className="flex flex-wrap gap-4 text-sm">
            {(
              [
                ["token", "A token"],
                ["pairing", "A pairing code"],
                ["none", "Nothing"],
              ] as const
            ).map(([value, label]) => (
              <label key={value} className="inline-flex items-center gap-1.5">
                <input
                  type="radio"
                  name="auth-mode"
                  value={value}
                  checked={chosenMode === value}
                  onChange={() => setMode(value)}
                />
                {label}
              </label>
            ))}
          </div>
        </fieldset>
        {mode === "token" ? (
          <TextField
            label="Token"
            type="password"
            placeholder="act_…"
            value={token}
            onChange={(e) => setToken(e.target.value)}
            autoComplete="off"
            spellCheck={false}
            hint={
              server?.token !== undefined
                ? "Leave empty to keep the saved token."
                : "Create one with `agentcode token create` on the server."
            }
          />
        ) : null}
        {mode === "pairing" ? (
          <TextField
            label="Pairing code"
            value={code}
            onChange={(e) => setCode(e.target.value)}
            autoComplete="one-time-code"
            spellCheck={false}
            hint="A one-time code from `agentcode pair`; it is exchanged for a token."
          />
        ) : null}
        {error !== null ? (
          <p role="alert" className="rounded-md border border-danger/40 p-2 text-sm text-danger">
            {error}
          </p>
        ) : null}
      </form>
    </Dialog>
  );
}

function errorText(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

/** A name for a server from its address: the host, or the address itself. */
function hostOf(address: string): string {
  try {
    return new URL(address).host || address;
  } catch {
    return address;
  }
}
