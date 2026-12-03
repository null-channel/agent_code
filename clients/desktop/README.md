# @agentcode/desktop

The desktop app: a Tauri v2 window showing the web UI (`clients/web`), with a small Rust side
that does only what a web page cannot.

- Owner: work package **A9** (see `docs/build-plan.md` and `AGENTS.md`).
- Governed by: `docs/clients.md` section 4; `docs/architecture.md` sections 6, 7 and 11 (O2).

## What the shell does

| Job                                                                                                                                                                                                                                                 | Where                                 |
| --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------- |
| Carries JSON-RPC between the page and the local server's Unix socket, starting the server when none runs (the command-line bridge's rules: `<socket>.start` lock, `agentcode serve --detached --socket …`, output to `server.log`, 30 s to come up) | `src-tauri/src/bridge.rs`, `local.rs` |
| Carries JSON-RPC to servers reached over ssh (`ssh -T -- host agentcode connect --stdio`, ac-net's child-process transport); ssh's own messages go to `logs/ssh.log` and the last line is added to a close reason                                   | `src-tauri/src/target.rs`             |
| Keeps the server list (`servers.json`) and the web app's settings (`settings.json`) in the app's data directory, and tokens in the credential store (Keychain, Secret Service, Credential Manager) or, where none works, in `tokens.json` (0600)    | `src-tauri/src/store/`                |
| Finds `agentcode`: beside the app's executable (packaged), else on `PATH`                                                                                                                                                                           | `src-tauri/src/binary.rs`             |
| Notifications while the window is not focused (a click opens the session, on Linux), and the number of sessions waiting for an answer on the tray icon and the dock or taskbar badge                                                                | `src-tauri/src/notify.rs`             |

Everything else is the web app, mounted with the desktop's options:

- `storage`: `src/storage.ts`, backed by the shell instead of `localStorage`;
- `connectorFor`: `src/servers.ts`. `local://this-computer` and `ssh://<destination>` go to
  the shell (`src/transport.ts`, a `Transport` over a Tauri channel); `ws://` and `wss://`
  use the web app's own WebSocket transport, as in a browser;
- `initialServers`: "This computer" (`local://this-computer`), which needs no token;
- `clientInfo`: `agentcode.desktop`, kind `desktop`;
- a `desktop` feature (`src/feature.tsx`): the attention watcher (notifications, waiting
  count) and Settings > Desktop (ssh servers, notifications on or off, where things are kept).

When the program is missing and no local server answers, the window first shows a screen
saying what is missing, where it looked and how to get it (`src/missing.tsx`); servers on
other machines still work from there.

## What it does not do

No update check (there is no updater at all), no analytics, no crash reporting, no network
use of its own: the only connections are to the servers in the list. The capability file
allows the window Tauri's core defaults and this app's ten commands, nothing else.

## Layout

```
index.html, vite.config.ts   the window's page (built into dist/)
src/
  main.tsx                   entry: boots inside the shell, refuses to run elsewhere
  boot.tsx                   loads info and storage, the missing screen, mounts the web app
  host.ts                    the shell as the page sees it (the only Tauri imports)
  transport.ts               link transport over a channel: batching, order, close, size limit
  servers.ts                 local and ssh addresses, connectorFor
  storage.ts                 the web app's storage, kept by the shell
  attention.ts               status changes -> notifications and the waiting count
  feature.tsx, settings.tsx  the desktop feature and its settings page
  missing.tsx                the "program not found" screen
  test/                      fake shell, fixtures and their replay server
src-tauri/                   the Rust side: its own Cargo.toml and Cargo.lock
scripts/check-rust.sh        fmt, clippy, unit tests of the Rust side
scripts/build-app.sh         the agentcode binary, then `tauri build` with it shipped beside
```

## Commands

```sh
just check-pkg desktop                 # typecheck, Biome, Vitest, driver-name lint
clients/desktop/scripts/check-rust.sh  # Rust: fmt, clippy -D warnings, tests (needs WebKitGTK 4.1 on Linux)
clients/desktop/scripts/build-app.sh   # release build; extra args go to `tauri build`,
                                       # e.g. --bundles deb, or --no-bundle
pnpm --filter @agentcode/desktop tauri dev   # run it, with the page from the vite dev server
```

The Rust side is not in the root Cargo workspace, because it needs WebKitGTK and other
system libraries the rest of the repository does not; `just check` does not build it. Run
`scripts/check-rust.sh` where those libraries are installed.

## Tests

- Rust (`cargo test` in `src-tauri`): the bridge against an in-process fake server on a Unix
  socket (order, batches, refused messages, 8 MiB messages and the 16 MiB limit, the server
  dying, reconnecting to a restarted server, closing from the page, a page that went away);
  starting the local server (already running, started once by two starters at once, started
  again after it died, a server that exits during start, a timeout, no binary, the exact
  command line); the server list and tokens with a fake credential store, its failure, and
  the file fallback with its modes; the binary lookup; the capability file.
- TypeScript (Vitest, jsdom): the link transport over a faked Tauri channel; every recorded
  scenario in `fixtures/` through a real `AgentClient` on that transport (recorded
  disconnects open new links); storage under the web app's real `ServerList`; addresses;
  attention; and the whole page booted against a fake shell.

No test opens a window.

## Swapping the shell

The shell is kept small so another one (Electron, say) is a few days' work. The page talks to
the shell only through `Host` in `src/host.ts`: `invoke(command, args)`, `channel(onmessage)`
and `listen(event, handler)`, with these commands and events:

| Command                          | Arguments                                                              | Answer                                                                                  |
| -------------------------------- | ---------------------------------------------------------------------- | --------------------------------------------------------------------------------------- |
| `desktop_info`                   |                                                                        | `DesktopInfo` (`src/context.ts`)                                                        |
| `servers_load` / `servers_save`  | `{ list }`                                                             | `{ servers: [{id, name, url, token?}], currentId }`                                     |
| `settings_load` / `settings_set` | `{ key, value \| null }`                                               | `{ [key]: value }`                                                                      |
| `link_open`                      | `{ target: {kind: "local"} \| {kind: "ssh", host}, onEvent: channel }` | link id; then `{type: "message", text}` … `{type: "closed", by, reason}` on the channel |
| `link_send`                      | `{ id, messages: string[] }`                                           |                                                                                         |
| `link_close`                     | `{ id }`                                                               |                                                                                         |
| `notify`                         | `{ note: {title, body, serverId, sessionId} }`                         | whether it was shown                                                                    |
| `set_attention`                  | `{ waiting }`                                                          |                                                                                         |
| event `agentcode://open-session` | `{ serverId, sessionId }`                                              |                                                                                         |

To swap Tauri for another shell:

1. Write a `Host` for it (an Electron preload exposing `ipcRenderer.invoke` and a
   `MessagePort` per link, for example) and pass it to `boot` in `main.tsx`.
2. Reuse the Rust core, which knows nothing about Tauri: `bridge`, `local`, `target`,
   `store` and `binary` take plain values and an `EventSink`. Either keep them as a small
   helper process the new shell talks to over stdio, or port them (about 1,300 lines with no
   UI) to the new shell's language.
3. Replace `commands.rs`, `notify.rs` (notifications, tray, badge) and `lib.rs` (window,
   page reloads) with the new shell's equivalents, and `tauri.conf.json`,
   `capabilities/`, `build.rs` and `scripts/build-app.sh` with its packaging.

Nothing in `clients/web` changes.

## Known limits

- Unix only (Linux, macOS), like `ac-net`'s Unix socket and child-process transports.
- A click on a notification opens its session on Linux; on macOS the notification shows
  without a click action.
- Notifications and the waiting count follow the server the window is connected to.
- The web app's own server dialog accepts only `ws://` and `wss://` addresses, so ssh
  servers are added, and "This computer" is restored, under Settings > Desktop.
- "This computer" is added back on the next start if it was removed.
