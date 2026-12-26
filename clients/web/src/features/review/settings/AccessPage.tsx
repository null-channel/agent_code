// Settings, Access: the tokens of the current server (create with a name and scopes, the
// secret shown once; list; revoke) and pairing codes for new clients. Everything here needs
// the `admin` scope; without it the page shows nothing that acts.

import type {
  AuthPairStartResult,
  AuthTokenCreateResult,
  Scope,
  TokenInfo,
} from "@agentcode/protocol";
import { type FormEvent, useState } from "react";
import {
  Button,
  cx,
  Dialog,
  formatDateTime,
  hasScope,
  IconButton,
  RelativeTime,
  SelectField,
  TextField,
  useApp,
  useWording,
} from "../../../common";
import { activateAttrs } from "../../../common/hooks/keys";
import { phoneAddress } from "../../../common/mobile-endpoint";
import type { ConnectionInfo, SettingsPageProps } from "../../../extensions/types";
import { connectionKey, useLoad } from "../shared/load";
import { ErrorLine, LoadState, Muted } from "../shared/ui";
import { ROW_FOCUS, SettingRow, settingRowAttrs, useSettingRows } from "./rows";

const SCOPES: readonly (readonly [Scope, string])[] = [
  ["read", "read: list, view, diffs and usage"],
  ["operate", "operate: start sessions and turns, answer requests, revert"],
  ["admin", "admin: tokens, pairing, telemetry and configuration"],
];

const EXPIRIES: readonly (readonly [string, string, number | null])[] = [
  ["never", "Never", null],
  ["1d", "In 1 day", 1],
  ["30d", "In 30 days", 30],
  ["90d", "In 90 days", 90],
  ["365d", "In a year", 365],
];

const TTLS: readonly (readonly [string, string])[] = [
  ["", "Server default"],
  ["300", "5 minutes"],
  ["900", "15 minutes"],
  ["3600", "1 hour"],
];

export function AccessPage({ connection }: SettingsPageProps) {
  const { thisClient } = useWording();
  useSettingRows();
  if (connection === null) return <Muted>Not connected.</Muted>;
  if (!hasScope(connection.scopes, "admin")) {
    return (
      <Muted>
        Managing tokens and pairing needs a token with the admin scope. The token {thisClient} uses
        for {connection.server.server.name} does not have it.
      </Muted>
    );
  }
  // Keyed by server: nothing loaded from one server is shown or acted on under another.
  return <Access key={connection.server.server.id} connection={connection} />;
}

function ScopePicker({
  value,
  onChange,
  legend,
  rows,
}: {
  readonly value: readonly Scope[];
  readonly onChange: (v: Scope[]) => void;
  readonly legend: string;
  /** Prefix of the checkboxes' row ids. */
  readonly rows: string;
}) {
  return (
    <fieldset className="flex flex-col gap-1">
      <legend className="mb-1 text-sm font-medium">{legend}</legend>
      {SCOPES.map(([s, label]) => (
        <label
          key={s}
          className={cx("inline-flex items-center gap-2 text-sm", ROW_FOCUS)}
          {...settingRowAttrs(`${rows}:${s}`)}
        >
          <input
            {...activateAttrs}
            type="checkbox"
            checked={value.includes(s)}
            onChange={(e) =>
              onChange(
                e.target.checked
                  ? SCOPES.map(([x]) => x).filter((x) => x === s || value.includes(x))
                  : value.filter((x) => x !== s),
              )
            }
          />
          {label}
        </label>
      ))}
    </fieldset>
  );
}

function CopyValue({
  label,
  value,
  secret = true,
}: {
  readonly label: string;
  readonly value: string;
  readonly secret?: boolean;
}) {
  return (
    <div
      className={cx("flex items-center gap-2 border border-line bg-raised p-2", ROW_FOCUS)}
      {...settingRowAttrs(secret ? `secret:${label}` : "phone-address", value)}
    >
      <code
        data-secret={secret ? label : undefined}
        className="min-w-0 flex-1 font-mono text-sm break-all select-all"
      >
        {value}
      </code>
      <IconButton
        icon="copy"
        label={`Copy ${label.toLowerCase()}`}
        size="sm"
        onClick={() => {
          void navigator.clipboard?.writeText(value).catch(() => {});
        }}
        {...activateAttrs}
      />
    </div>
  );
}

function Access({ connection }: { readonly connection: ConnectionInfo }) {
  const { thisClient } = useWording();
  const { call } = connection;
  const [tokens, reload] = useLoad(`tokens|${connectionKey(connection)}`, () =>
    call("auth/token/list", {}),
  );
  const [revoking, setRevoking] = useState<TokenInfo | null>(null);
  const [revokeError, setRevokeError] = useState<unknown>(null);

  return (
    <div className="flex flex-col gap-6">
      <section aria-label="Tokens" className="flex flex-col gap-2">
        <h3 className="text-sm font-semibold">Tokens of {connection.server.server.name}</h3>
        <LoadState loaded={tokens} what="tokens" />
        {tokens.state === "ok" ? (
          <ul className="flex flex-col divide-y divide-line rounded-md border border-line">
            {tokens.value.tokens.map((t) => (
              <li
                key={t.id}
                data-token={t.id}
                className={cx("flex flex-wrap items-center gap-2 p-3", ROW_FOCUS)}
                {...settingRowAttrs(`token:${t.id}`, t.name)}
              >
                <div className="min-w-0 flex-1">
                  <p className="text-sm font-medium">{t.name}</p>
                  <p className="text-xs text-muted">
                    {t.scopes.join(", ")} · created {formatDateTime(t.created_at)} · last used{" "}
                    {t.last_used_at !== undefined ? <RelativeTime ts={t.last_used_at} /> : "never"}{" "}
                    ·{" "}
                    {t.expires_at !== undefined
                      ? `expires ${formatDateTime(t.expires_at)}`
                      : "does not expire"}
                  </p>
                </div>
                <Button
                  size="sm"
                  variant="ghost"
                  aria-label={`Revoke ${t.name}`}
                  onClick={() => setRevoking(t)}
                  {...activateAttrs}
                >
                  Revoke
                </Button>
              </li>
            ))}
            {tokens.value.tokens.length === 0 ? (
              <li className="p-3 text-sm text-muted">No tokens.</li>
            ) : null}
          </ul>
        ) : null}
        {revokeError !== null ? <ErrorLine error={revokeError} /> : null}
      </section>

      <CreateToken connection={connection} onCreated={reload} />
      <Pairing connection={connection} />

      {revoking !== null ? (
        <Dialog
          open
          onClose={() => setRevoking(null)}
          title={`Revoke ${revoking.name}?`}
          description={`It stops working at once, and connections using it are closed. If ${thisClient} uses it, it will need a new token.`}
          footer={
            <>
              <Button onClick={() => setRevoking(null)}>Cancel</Button>
              <Button
                variant="danger"
                onClick={() => {
                  const id = revoking.id;
                  setRevoking(null);
                  setRevokeError(null);
                  call("auth/token/revoke", { token_id: id }).then(reload, setRevokeError);
                }}
              >
                Revoke
              </Button>
            </>
          }
        />
      ) : null}
    </div>
  );
}

function CreateToken({
  connection,
  onCreated,
}: {
  readonly connection: ConnectionInfo;
  readonly onCreated: () => void;
}) {
  const [name, setName] = useState("");
  const [scopes, setScopes] = useState<Scope[]>(["read", "operate"]);
  const [expiry, setExpiry] = useState("never");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>(null);
  const [created, setCreated] = useState<AuthTokenCreateResult | null>(null);

  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (name.trim() === "" || scopes.length === 0) return;
    const days = EXPIRIES.find(([k]) => k === expiry)?.[2] ?? null;
    setBusy(true);
    setError(null);
    connection
      .call("auth/token/create", {
        name: name.trim(),
        scopes,
        ...(days !== null
          ? { expires_at: new Date(Date.now() + days * 86_400_000).toISOString() }
          : {}),
      })
      .then(
        (r) => {
          setCreated(r);
          setName("");
          setBusy(false);
          onCreated();
        },
        (err: unknown) => {
          setError(err);
          setBusy(false);
        },
      );
  };

  return (
    <section aria-label="New token" className="flex flex-col gap-3">
      <h3 className="text-sm font-semibold">New token</h3>
      {created !== null ? (
        <div role="status" className="flex flex-col gap-2 rounded-md border border-ok p-3 text-sm">
          <p>
            Token <strong>{created.token.name}</strong> created. Copy its secret now: this is the
            only time it is shown.
          </p>
          <CopyValue label="Token secret" value={created.secret} />
          <div>
            <SettingRow id="token-done" inline>
              <Button size="sm" onClick={() => setCreated(null)} {...activateAttrs}>
                Done
              </Button>
            </SettingRow>
          </div>
        </div>
      ) : null}
      <form onSubmit={submit} className="flex max-w-md flex-col gap-3">
        <SettingRow id="token-name">
          <TextField
            label="Name"
            hint="To recognise it by, for example laptop."
            value={name}
            onChange={(e) => setName(e.target.value)}
            {...activateAttrs}
          />
        </SettingRow>
        <ScopePicker legend="Scopes" value={scopes} onChange={setScopes} rows="token-scope" />
        <SettingRow id="token-expires">
          <SelectField
            label="Expires"
            value={expiry}
            onChange={(e) => setExpiry(e.target.value)}
            {...activateAttrs}
          >
            {EXPIRIES.map(([k, label]) => (
              <option key={k} value={k}>
                {label}
              </option>
            ))}
          </SelectField>
        </SettingRow>
        {error !== null ? <ErrorLine error={error} /> : null}
        <div>
          <SettingRow id="token-create" inline>
            <Button
              type="submit"
              variant="primary"
              disabled={busy || name.trim() === "" || scopes.length === 0}
              {...activateAttrs}
            >
              Create token
            </Button>
          </SettingRow>
        </div>
      </form>
    </section>
  );
}

function PhoneAddress({ connection }: { readonly connection: ConnectionInfo }) {
  // An active WSS URL can include the real DNS name and a reverse proxy route
  // even when the daemon itself only sees a plaintext loopback listener.
  const current = phoneAddress(useApp().connection.server?.url ?? "");
  const [info] = useLoad(
    !current && hasScope(connection.scopes, "read") ? connectionKey(connection) : null,
    () => connection.call("server/info", {}),
  );
  const transports = info.state === "ok" ? info.value.transports : undefined;
  const secure = transports?.filter((t) => t.kind === "websocket" && t.tls);
  const address = current ?? secure?.map((t) => phoneAddress(`wss://${t.address}`)).find(Boolean);
  if (address) {
    return (
      <div className="flex flex-col gap-1 text-sm">
        <h4 className="font-medium">Phone server address</h4>
        <CopyValue label="Server address" value={address} secret={false} />
        <Muted>
          Port {new URL(address).port || "443"}. Enter the full address on your phone. The wss://
          prefix is optional.
          {!current &&
            " If the certificate uses a DNS name, use that name in place of the IP address."}
        </Muted>
      </div>
    );
  }
  if (info.state === "loading") return <Muted>Checking the phone server address…</Muted>;
  const wildcard = secure?.find((t) => /^(?:0\.0\.0\.0|\[::\]):\d+$/.test(t.address));
  if (wildcard) {
    return (
      <Muted>
        Port {wildcard.address.split(":").at(-1)} on all interfaces. Replace HOST with a reachable
        IP address or hostname on the TLS certificate and enter{" "}
        <code>wss://HOST:{wildcard.address.split(":").at(-1)}/ws</code> on your phone.
      </Muted>
    );
  }
  if (!transports) return <Muted>Enter the server’s secure WebSocket address on your phone.</Muted>;
  return (
    <Muted>
      {secure?.length
        ? "The secure listener is local to the server."
        : "This server has no secure WebSocket listener."}{" "}
      No phone port is available directly. Creating a code won’t open one. Use a reachable WSS proxy
      or start the server with <code>--listen</code>, <code>--tls-cert</code> and{" "}
      <code>--tls-key</code>.
    </Muted>
  );
}

function Pairing({ connection }: { readonly connection: ConnectionInfo }) {
  const [name, setName] = useState("");
  const [scopes, setScopes] = useState<Scope[]>(["read", "operate"]);
  const [ttl, setTtl] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>(null);
  const [code, setCode] = useState<AuthPairStartResult | null>(null);

  const start = (e: FormEvent) => {
    e.preventDefault();
    if (scopes.length === 0) return;
    setBusy(true);
    setError(null);
    connection
      .call("auth/pair/start", {
        scopes,
        ...(name.trim() !== "" ? { name: name.trim() } : {}),
        ...(ttl !== "" ? { ttl_secs: Number(ttl) } : {}),
      })
      .then(
        (r) => {
          setCode(r);
          setBusy(false);
        },
        (err: unknown) => {
          setError(err);
          setBusy(false);
        },
      );
  };

  return (
    <section aria-label="Pairing" className="flex flex-col gap-3">
      <h3 className="text-sm font-semibold">Pair a new client</h3>
      <p className="text-sm text-muted">
        A one-time code to type into a new client instead of a token. The client gets its own token
        when it redeems the code.
      </p>
      <PhoneAddress connection={connection} />
      {code !== null ? (
        <div role="status" className="flex flex-col gap-2 rounded-md border border-ok p-3 text-sm">
          <CopyValue label="Pairing code" value={code.code} />
          <p>Works once, until {formatDateTime(code.expires_at)}.</p>
        </div>
      ) : null}
      <form onSubmit={start} className="flex max-w-md flex-col gap-3">
        <SettingRow id="pair-name">
          <TextField
            label="Token name"
            hint="Leave empty to use the new client's name."
            value={name}
            onChange={(e) => setName(e.target.value)}
            {...activateAttrs}
          />
        </SettingRow>
        <ScopePicker
          legend="Scopes for the new client"
          value={scopes}
          onChange={setScopes}
          rows="pair-scope"
        />
        <Muted>
          Running workflows from a phone requires read, operate and admin. Only grant admin to a
          trusted device.
        </Muted>
        <SettingRow id="pair-ttl">
          <SelectField
            label="Code valid for"
            value={ttl}
            onChange={(e) => setTtl(e.target.value)}
            {...activateAttrs}
          >
            {TTLS.map(([k, label]) => (
              <option key={k} value={k}>
                {label}
              </option>
            ))}
          </SelectField>
        </SettingRow>
        {error !== null ? <ErrorLine error={error} /> : null}
        <div>
          <SettingRow id="pair-create" inline>
            <Button
              type="submit"
              variant="primary"
              disabled={busy || scopes.length === 0}
              {...activateAttrs}
            >
              Create pairing code
            </Button>
          </SettingRow>
        </div>
      </form>
    </section>
  );
}
