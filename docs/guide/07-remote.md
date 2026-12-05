# 7. Remote use

The server runs where your code is. When that is another machine (a
workstation, a build box, a VM), you can use it from your laptop in two ways:

- **Over SSH.** Your editor runs `agentcode connect --stdio` on the other
  machine through `ssh`. Nothing listens on the network, and SSH does the
  authentication. This is the simplest choice.
- **Over WebSocket.** The server listens on a network address, and clients
  connect with a token. Use this for the web UI, or when SSH is not an option.

On its own machine, the server listens only on its Unix socket, which only
your user can open.

## Over SSH

```sh
agentcode --ssh devbox agents
```

This runs `ssh -T -- devbox agentcode connect --stdio` and talks to the server
on `devbox` through it, starting one there if none is running. Any name `ssh`
understands works, including hosts from `~/.ssh/config`. No token is needed.

`agentcode` must be on the remote `PATH` for a non-interactive SSH command,
which often differs from your login shell's. If it is not, name the remote
program in the servers file (below) with `remote_command`.

## The servers file

`~/.config/agentcode/servers.toml` gives remote servers names, so that
`--server NAME` (and the Neovim plugin's `server` option) can use them:

```toml
[servers.devbox]
ssh = "devbox"
remote_command = "/home/you/.local/bin/agentcode"   # optional, default "agentcode"

[servers.work]
url = "wss://work.example.com:7433"
token_file = "~/.config/agentcode/tokens/work"
fingerprint = "sha256:EF:E4:C8:E8:7E:DB:5D:88:59:A8:EB:F5:5A:1D:1B:2D:8F:43:5B:DE:AE:01:D5:28:6F:1A:63:AD:DA:7B:54:8A"
```

| Key | Meaning |
|-----|---------|
| `ssh` | The host to reach over SSH. |
| `remote_command` | With `ssh`: the `agentcode` program on the remote machine. Default `agentcode`. |
| `url` | The WebSocket address, `ws://` or `wss://`. The path `/ws` is added when the URL has none. |
| `token_file` | With `url`: a file holding the token. A leading `~/` is expanded. |
| `ca_file` | With `url`: a PEM file of extra certificate authorities to trust. |
| `fingerprint` | With `url`: accept only a server certificate with this SHA-256 fingerprint (see TLS below). |

Each entry needs exactly one of `ssh` and `url`. An entry with `fingerprint`
or `ca_file` must have a `wss://` URL ([below](#tls)). The file itself must be
yours and private ([below](#private-files)). Then:

```sh
agentcode --server devbox sessions
```

In Neovim, set `server = "devbox"` in `setup()`, or switch at any time with
`:AgentCode connect devbox` (`:AgentCode connect` alone goes back to the local
server). A name that is not in the file is an error that lists the names that
are:

```
agentcode: no server named `nope` in /home/you/.config/agentcode/servers.toml (known: devbox, work)
```

## Listening on the network

```sh
agentcode serve --listen 127.0.0.1:7433
```

`--listen` adds a WebSocket listener next to the Unix socket. The server logs
`listening for WebSocket connections address=127.0.0.1:7433 tls=false`. There
is no default port; 7433 is only an example.

Every WebSocket connection needs a token, even on loopback; only the Unix
socket is trusted without one:

```
agentcode: server ws://127.0.0.1:7433 refused the connection: a token is required
```

The rule for plaintext: a listener on a loopback address (`127.0.0.1`,
`::1`) may be plaintext. On any other address, including `0.0.0.0`, the
server needs TLS or an explicit `--allow-plaintext`:

```
agentcode: refusing to listen on 0.0.0.0:7433 without TLS: only loopback addresses may be plaintext unless plaintext is explicitly allowed
```

`/healthz` on the listener answers without a token (`{"protocol":1}`), for
health checks.

### Before a client authenticates

Anyone who can reach the listener can open a connection, so a connection
that has not yet authenticated is kept on a short leash:

- It may only authenticate (`initialize` with a token) or redeem a pairing
  code. Anything else closes it.
- It may send at most 64 KiB in all before authenticating, so no message
  larger than that. A frame that announces more is refused at its header.
- It must authenticate within about ten seconds of connecting, or it is
  closed.
- Unauthenticated connections have their own small pool: 64 at a time, and
  at most 16 from one address (an IPv6 address counts by its /64). When the
  pool or an address's share is full, the oldest unauthenticated connection
  of the address holding the most is closed to make room. A peer that opens
  connections and never authenticates therefore pushes out its own, not
  yours.
- Authenticated connections (up to 256) are counted apart and are never
  closed to make room for unauthenticated ones.

None of this applies to the Unix socket or to `connect --stdio`. These
limits are fixed; there are no settings for them.

## Tokens and scopes

Create a token on the server machine (through its Unix socket):

```sh
agentcode token create laptop --expires-in 30d
```

```
Created token tok_01a23b8266e8759d9beb865b8fcc050b (laptop) with scopes read,operate.
Its secret is shown only now; store it somewhere safe:
act_f6e5…
```

The secret is printed once and stored on the server only as a hash. To write
it straight to a file (mode 0600) instead of printing it:

```sh
agentcode token create laptop --save ~/laptop.token
```

```
Created token tok_01a23b8266ef7032994db7ce9c8740a3 (laptop) with scopes read,operate.
The secret was written to /home/you/laptop.token.
```

A token carries scopes. Scopes do not include one another: a token can do
exactly what its scopes list.

| Scope | Allows |
|-------|--------|
| `read` | Listing and reading: sessions, projects, agents, diffs, usage. |
| `operate` | Working: creating sessions, starting and interrupting turns, answering requests, reverting. Checking a trusted project's own agents (`agentcode agents --project ... --probe`), which starts their programs, needs it as well as `read`. |
| `admin` | Managing: tokens, pairing codes, the telemetry setting, trusting or untrusting a project ([chapter 10](10-project-trust.md)). |

`token create` gives `read` and `operate` unless you name scopes with
`--scope` (repeatable, or comma-separated: `--scope read,admin`).
`--expires-in` takes a duration such as `12h`, `30d` or `2w`; without it the
token does not expire. A call that needs a scope the token lacks fails:

```
agentcode: this needs the `admin` scope
```

```sh
agentcode token list
```

```
ID                                    NAME    SCOPES        CREATED                   LAST USED                 EXPIRES
tok_01a23b8266e8759d9beb865b8fcc050b  laptop  read,operate  2026-12-03T10:45:31.496Z  2026-12-03T10:46:01.801Z  2027-01-02T10:45:31.496Z
```

```sh
agentcode token revoke tok_01a23b8266e8759d9beb865b8fcc050b
```

```
Revoked token tok_01a23b8266e8759d9beb865b8fcc050b.
```

A revoked or expired token cannot connect again, and connections already
using it are closed by the server's periodic maintenance (every ten minutes
by default).

On the client, use the token with `--url` and `--token-file` (or the
`AGENTCODE_TOKEN` environment variable), or with `token_file` in
`servers.toml`:

```sh
agentcode --url wss://work.example.com:7433 --token-file ~/laptop.token agents
```

## Pairing

A pairing code is a short, one-time code that a client exchanges for a token,
so you do not have to copy a long secret between machines:

```sh
agentcode pair --name phone
```

```
Pairing code: F927-CVVF
It works once and expires at 2026-12-03T10:55:31.518Z.
```

The code is valid for five minutes unless you give `--ttl SECS` (at most one
hour). The token it turns into gets `read` and `operate`, or the scopes you
name with `--scope`, and the name from `--name`.

Wrong codes are limited three ways:

- a connection that tries five wrong codes is closed (`pairing_attempts` in
  `[server.limits]`);
- one source address that gets ten codes wrong within a minute is refused
  until the minute has passed;
- after twenty wrong codes within a minute from anywhere, only an address
  with no failure in that minute may try.

A refused attempt gets `too many failed pairing attempts; try again later`.
So a peer guessing codes locks out only itself, and you can still pair from
another address. All loopback addresses count as one source, though, so a
process on the server's own machine can keep pairing over a loopback
listener blocked; `agentcode token create` over the Unix socket always
works.

A client redeems the code when it connects. The web UI's "add server" dialog
has a pairing-code option for this. The command-line program has no
pairing step; give it a token instead.

## TLS

To serve the WebSocket listener over TLS, give a certificate and its key, both
PEM files:

```sh
agentcode serve --listen 0.0.0.0:7433 --tls-cert cert.pem --tls-key key.pem
```

With a certificate from a public authority, clients connect to
`wss://host:7433` with no further setup. With a private authority, give
clients its certificate as `ca_file` in `servers.toml`.

For a self-signed certificate, pin its fingerprint instead. Create one, for
example with OpenSSL:

```sh
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes \
  -keyout key.pem -out cert.pem -days 365 \
  -subj "/CN=devbox" -addext "subjectAltName=DNS:devbox"
chmod 600 key.pem
openssl x509 -in cert.pem -noout -fingerprint -sha256
```

```
sha256 Fingerprint=EF:E4:C8:E8:7E:DB:5D:88:59:A8:EB:F5:5A:1D:1B:2D:8F:43:5B:DE:AE:01:D5:28:6F:1A:63:AD:DA:7B:54:8A
```

and put it in the client's `servers.toml` as
`fingerprint = "sha256:EF:E4:…"` (the hex with or without colons, with or
without the `sha256:` prefix). With a pin, the client accepts exactly that
certificate and nothing else; the host name and authorities are not
consulted. Without a pin or a trusted authority, a self-signed certificate is
refused:

```
agentcode: cannot reach server work: transport error: cannot reach wss://work.example.com:7433: TLS handshake failed: invalid peer certificate: ...
```

A pin or a `ca_file` on an entry whose URL is `ws://` is refused before
anything is sent, because a plaintext connection would never check the
certificate and would send the token unencrypted:

```
agentcode: server `pinned`: `fingerprint` pins the server's certificate, but its url `ws://devbox:7433` is not wss://, so the connection would not use TLS: the certificate would never be checked and the token would be sent in plaintext. Use a wss:// url, or remove `fingerprint` and `ca_file` if this server really has no TLS
```

## Plaintext on a VPN

On a private network that already encrypts traffic, such as Tailscale or
WireGuard, you can skip TLS:

```sh
agentcode serve --listen 100.64.0.7:7433 --allow-plaintext
```

Tokens are still required. Use this only on an address that is reachable
through the VPN alone.

## Private files

Files that hold secrets, or say where they are, must be yours and readable
by you alone. The command-line program refuses a token file (`--token-file`,
`token_file`) or a `servers.toml` that another user can read or change, or
that belongs to someone else, and says how to fix it:

```
agentcode: servers file /home/you/.config/agentcode/servers.toml can be read or changed by other users (mode 644); refusing to use it. Make it private with `chmod 600 /home/you/.config/agentcode/servers.toml`
agentcode: token file /home/you/laptop.token can be read or changed by other users (mode 644); refusing to use it. Make it private with `chmod 600 /home/you/laptop.token`
```

Files agentcode writes are private from the start: `token create --save`
and `usage export -o` write a new file with mode 0600 and rename it into
place (replacing, not following, a link at that path). On the server, the
data directory is made 0700 even if it already existed with a looser mode,
and the database, its side files, the server log and the pid file are 0600
([chapter 4](04-configuration.md#where-things-live)). The database holds
every session transcript, so this matters on a machine you share.

## Browsers

Browser pages are allowed to connect only from loopback origins
(`http://localhost:…`, `http://127.0.0.1:…`) and the desktop app. To allow a
page served from another origin, add it:

```sh
agentcode serve --listen 0.0.0.0:7433 --tls-cert cert.pem --tls-key key.pem \
  --allow-origin https://devbox.example:7433
```

`--web DIR` serves a built web UI from `DIR` on the same listener. Its Vim keys are in
[chapter 11](11-keyboard.md).

## When the connection drops

The Neovim plugin talks to the server through the bridge,
`agentcode connect --stdio`. The bridge owns the connection, so the editor
does not have to:

- It reports its state to the editor as `bridge/status` notifications:
  `connecting` (with the attempt number), `connected`, and `disconnected`
  (with the reason).
- When the connection drops it tries again, after 0.2 seconds at first,
  doubling up to 5 seconds between attempts, for as long as the editor runs.
  For the local server it starts a new server if the old one is gone.
- After reconnecting, it repeats the editor's handshake itself (with the
  token), then reports `connected`. The plugin then catches up on every
  session it shows, from the last event it saw, so nothing is lost. The
  statusline says `reconnecting` meanwhile.
- A request the editor sends while disconnected is answered at once with an
  error saying the bridge is not connected; so is a request that was in
  flight when the connection dropped.
- When the server refuses the handshake for a reason that will not go away (an
  unknown, revoked or expired token), the bridge reports `disconnected` with
  the reason and `not retrying`, and stops trying.

A session's work goes on on the server while you are disconnected: a running
turn continues, and a request waits for an answer.
