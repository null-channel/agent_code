# agentcode desktop

An application you install and open: a window showing the agentcode web UI, with a small
Tauri v2 shell around it that starts a local agentcode server when none is running, talks to
it over its Unix socket, reaches your other servers over ssh or WebSocket, keeps the server
list and tokens, opens links from agent output in your browser, and sends a notification when
a session finishes a turn or needs an answer.

The tray shows a mint prompt with a steady cursor. The cursor turns into three typing dots
while any unarchived session on the connected server is running. Waiting for an answer stops
the dots unless another session is still running. The tooltip shows the waiting count.

- Owner: work packages **A9**, **D1** (see `docs/build-plan.md` and `AGENTS.md`).
- Governed by: `docs/clients.md` section 4; `docs/architecture.md` sections 6, 7 and 11 (O2);
  `docs/metrics.md` section 2.1 (the first-launch telemetry question).

## Build, install, run, uninstall (Linux, for your user, no root)

You need: Rust (the toolchain in `rust-toolchain.toml`), Node 22 and pnpm, and the
WebKitGTK 4.1 development files (`webkit2gtk-4.1`; on Debian and Ubuntu
`libwebkit2gtk-4.1-dev`, on Fedora `webkit2gtk4.1-devel`, on Arch `webkit2gtk-4.1`). The Linux tray
uses StatusNotifierItem. To run Claude sessions you need
Node 18.14 or later on your `PATH`, and npm or pnpm at install time.

```sh
just install-desktop                           # the three steps below, from anywhere in the checkout
```

```sh
pnpm install                                   # once, in the checkout
clients/desktop/scripts/build-app.sh           # release build: the app, agentcode, the Claude driver
clients/desktop/scripts/install.sh             # install for your user
```

Then start **agentcode** from your application launcher, or run
`~/.local/share/agentcode-desktop/bin/agentcode-desktop` (also linked as
`~/.local/bin/agentcode-desktop`). To remove it:

```sh
~/.local/share/agentcode-desktop/uninstall.sh  # or clients/desktop/scripts/uninstall.sh
```

What the install puts where (every path is listed in
`~/.local/share/agentcode-desktop/install-manifest.txt`, and the uninstall removes exactly
those; `AGENTCODE_PREFIX` moves the first three). The install refuses to write over any of
these paths that a previous install did not put there, so the uninstall never deletes a file of
yours (a prefix of `~/.local`, whose `bin` would hold your own `agentcode`, is refused too):

| Path                                                                                  | What                                                                                                                                                                                                                                                            |
| ------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `~/.local/share/agentcode-desktop/bin/agentcode-desktop`                              | the app                                                                                                                                                                                                                                                         |
| `~/.local/share/agentcode-desktop/bin/agentcode`                                      | the agentcode program, beside the app, where the app looks for it first                                                                                                                                                                                         |
| `~/.local/share/agentcode-desktop/lib/agentcode/`                                     | the Claude agent's driver (`driver-claude/main.mjs`, where agentcode looks: `<bin>/../lib/agentcode/driver-claude/main.mjs`, see `crates/ac-cli/src/claude.rs`) and its dependency, the Claude Agent SDK, installed in `node_modules` there by your npm or pnpm |
| `~/.local/share/applications/dev.agentcode.desktop.desktop`                           | the launcher entry                                                                                                                                                                                                                                              |
| `~/.local/share/icons/hicolor/{32x32,128x128,256x256}/apps/dev.agentcode.desktop.png` | its icon                                                                                                                                                                                                                                                        |
| `~/.local/bin/agentcode-desktop`                                                      | a link to the app                                                                                                                                                                                                                                               |

The Claude Agent SDK is not shipped inside the app: its licence does not allow it to be
bundled into something this project distributes, so the install script fetches it from the
npm registry with your own package manager (`AGENTCODE_PM=npm` or `pnpm` to choose;
`AGENTCODE_SKIP_CLAUDE=1` to install without it). Codex and ACP agents need their own
programs installed as usual.

### Where it keeps things

| Path                                                                                                             | What                                                                                                                |
| ---------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------- |
| `~/.local/share/dev.agentcode.desktop/servers.json`                                                              | the server list (names, addresses)                                                                                  |
| your credential store (Secret Service, Keychain), else `~/.local/share/dev.agentcode.desktop/tokens.json` (0600) | tokens of WebSocket servers                                                                                         |
| `~/.local/share/dev.agentcode.desktop/settings.json`                                                             | the web app's preferences, notifications on or off, whether the telemetry question was asked                        |
| `~/.local/share/dev.agentcode.desktop/logs/ssh.log`                                                              | ssh's own messages                                                                                                  |
| `~/.local/share/dev.agentcode.desktop/` (WebKit's own directories)                                               | the web view's caches; the directory is made 0700 before the window opens (narrowed from an earlier version's 0755) |
| `~/.local/share/agentcode/`                                                                                      | the local server's data and `server.log` (the server's, not the app's)                                              |
| `$XDG_RUNTIME_DIR/agentcode/agentcode.sock`                                                                      | the local server's socket                                                                                           |

The uninstall leaves all of these. Delete `~/.local/share/dev.agentcode.desktop` to forget the
app's settings; the server's data is shared with the command-line program and editors.

### The environment the server gets

An app started from a launcher gets the desktop session's environment, not your terminal's:
`PATH` has no `~/.local/bin` and no Node version manager, and nothing your shell's startup
files export is there. A server started with that reports agents as not installed that work
in your terminal, or runs a different copy of one. So before the app starts the local server
(or `ssh`), it asks your login shell for its environment and starts them with exactly that,
as if you had run `agentcode serve` in a terminal:

- the shell is `$SHELL`, else the one the password database gives you; zsh, bash, fish, ksh
  and mksh are run as login and interactive shells (`-l -i`), sh, dash and ash as login
  shells;
- it is asked only when a server or `ssh` is about to be started, in a session of its own
  (it has no terminal), and has ten seconds. The answer is kept for as long as the app runs;
  a shell that did not answer is asked once more the next time, and then no more;
- `AGENTCODE_RESOLVING_ENVIRONMENT=1` is set while it is asked, so a startup file can leave
  out what only makes sense in a terminal (starting tmux, printing a banner). Put such a
  test around those parts only, after your `PATH` and exports: returning from the whole
  file would skip the very settings the app is asking for;
- `AGENTCODE_SHELL_ENV=0` in the app's environment turns this off.

A startup file that asks for a secret (`ssh-add`, a password manager filling in an API key)
asks when the app starts a server, and in a window, since the shell has no terminal. Left
unanswered, the shell runs out of time.

When the shell cannot be asked (another shell, a startup file that replaces the shell or
does not return in time), the server gets the app's own environment and a line the app adds
to `~/.local/share/agentcode/server.log` says why. To see what the app gets, ask the same
way in a terminal:

```sh
AGENTCODE_RESOLVING_ENVIRONMENT=1 setsid -w "$SHELL" -l -i -c 'command env -0' </dev/null \
  | tr '\0' '\n' | grep '^PATH='
```

A server that is already running keeps the environment it was started with. After changing
your startup files, or to replace a server started before this was done, quit the app, stop
the server (`pkill -f "agentcode serve"`) and open the app again.

### Other bundle formats

`scripts/build-app.sh --bundles deb` (or `rpm`, `appimage`) passes the choice to
`tauri build`. Tauri writes the Debian and RPM packages itself, from the same release build;
they put the app and `agentcode` in `/usr/bin`, depend on `libwebkit2gtk-4.1-0`,
`libgtk-3-0` and `libayatana-appindicator3-1`, and need root to install. `--bundles deb` was
built here (about 21 MiB); note that Tauri's bundler downloads a small GStreamer plugin
(`libgsttauriasset.so`, from Tauri's GitHub releases) into the package, and marks the release
executable as a deb build, so run a plain `build-app.sh` again (after `touch
src-tauri/src/main.rs`) before a per-user install. An AppImage needs Tauri's helper tools
(linuxdeploy and its plugins), which `tauri build` downloads from GitHub the first time; it
was not built here. None of these carries the Claude driver, for the licence reason above:
after installing one, build the driver (`pnpm --filter @agentcode/driver-claude run build`)
and point agentcode at it (`AGENTCODE_CLAUDE_BRIDGE` or `[drivers.claude] bridge`), or use
the per-user install, which is the supported way.

## What the shell does

| Job                                                                                                                                                                                                                                                                                                                                                                                                                                                                   | Where                                                 |
| --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------- |
| Carries JSON-RPC between the page and the local server's Unix socket, starting the server when none runs (the command-line bridge's rules: `<socket>.start` lock, `agentcode serve --detached --socket …`, output to `server.log`, 30 s to come up). The server keeps running after the app quits.                                                                                                                                                                    | `src-tauri/src/bridge.rs`, `local.rs`                 |
| Carries JSON-RPC to servers reached over ssh (`ssh -T -- host agentcode connect --stdio`, ac-net's child-process transport); ssh's own messages go to `logs/ssh.log` and the last line is added to a close reason                                                                                                                                                                                                                                                     | `src-tauri/src/target.rs`                             |
| Carries JSON-RPC to WebSocket servers (`ws://`, `wss://` against the system's trust roots, ac-net's client): the page has no network access of its own. A server in the saved list gets a full link; any other address only a check link (the handshake, see "Network access")                                                                                                                                                                                        | `src-tauri/src/target.rs`, `server_check.rs`          |
| Opens a link the person clicked in agent output in their default browser or mail program (`xdg-open`, `open` on macOS): `http`, `https` and `mailto` only, checked again here, the address shown first when it must be (see "Links")                                                                                                                                                                                                                                  | `src-tauri/src/external.rs`, `src/links.tsx`          |
| Makes the app's data directory private (0700) before the window, and so WebKit, is created (`"create": false` in `tauri.conf.json`; the window is opened in `setup`)                                                                                                                                                                                                                                                                                                  | `src-tauri/src/lib.rs`                                |
| Keeps the server list and the web app's settings in the app's data directory, and tokens in the credential store or, where none answers within 3 s of start, in `tokens.json` (0600). The credential store is asked on a thread of its own, so a hung Secret Service does not delay the window.                                                                                                                                                                       | `src-tauri/src/store/`                                |
| Finds `agentcode`: beside the app's executable, else on `PATH`                                                                                                                                                                                                                                                                                                                                                                                                        | `src-tauri/src/binary.rs`                             |
| Replaces a local server an older version left running: on the first connect it runs `agentcode stop --if-older --if-idle --no-start --socket …` (the program compares its build time with the server's `built_at`), so an older server with nothing going on is stopped and the connect starts the new one. One with a turn running or a request waiting is left, and the page shows a notice with "Restart server" (`local_server_outdated`, `local_server_restart`) | `src-tauri/src/older.rs`, `src/outdated.tsx`          |
| Starts the local server and `ssh` with the environment of your login shell, asked once (`$SHELL -l -i`), not the bare one a launcher gives an app: the server finds the agents your terminal finds (see "The environment the server gets")                                                                                                                                                                                                                            | `src-tauri/src/shell_env.rs`, `local.rs`, `target.rs` |
| Notifications while the window is not focused, through one handler for all of them (one bus connection, a bounded map of shown notifications); a click raises the window and opens the session (Linux). The number of sessions waiting for an answer on the tray icon and the badge.                                                                                                                                                                                  | `src-tauri/src/notify.rs`, `notify/`                  |

Everything else is the web app, mounted with the desktop's options:

- `storage`: `src/storage.ts`, backed by the shell instead of `localStorage`;
- `addresses`: `src/servers.ts`. The web app's own server dialog accepts
  `ssh://<destination>` (also typed as `ssh <destination>`) and `local://this-computer`, and
  asks no token for them;
- `connectorFor`: every server goes to the shell (`src/transport.ts`, a `Transport` over a
  Tauri channel): `local://this-computer`, `ssh://…`, and `ws://` and `wss://` too, after the
  page's server list has reached the shell (so a server just added gets a full link);
- `openLink`: links in agent output go to the shell's `open_link` (`src/links.tsx`);
- `wording`: where servers and tokens really are (`src/wording.ts`): the data directory's
  `servers.json`, and the credential store or the private `tokens.json`, as the shell found
  them at start; "this app" for "this browser";
- `initialServers`: "This computer", added back at every start if it was removed;
- `clientInfo`: `agentcode.desktop`, kind `desktop`;
- a `desktop` feature (`src/feature.tsx`): the attention watcher (notifications, waiting
  count), the first-launch telemetry question (`src/telemetry.tsx`) and Settings > Desktop.

The first launch asks once whether to send anonymous usage counts, with No as the default
(Escape is No, from wherever the focus is in it) and a button that shows exactly the report
the server would send, in a box the keyboard can scroll. The answer
is applied through the local server's `telemetry/set` (which records on the server that it
was asked) and kept in `settings.json`, so it is never asked again. It is not asked when the
server already has it as asked (`agentcode setup` asked) or when it is forced off there.

When the program is missing and no local server answers, the window first shows a screen
saying what is missing, where it looked and how to get it (`src/missing.tsx`).

### Keyboard

Use `Ctrl` + `+` or `Ctrl` + `=` to enlarge the text and controls, `Ctrl` + `-` to
shrink them and `Ctrl` + `0` to reset the zoom. These work even with Vim keys off.

The web app's Vim keys (`docs/keyboard.md`, the web README's "Keyboard: the Vim keys") work
in the window, and more of them than in a browser: `clientInfo` kind `desktop` tells the key
engine so, which frees `Ctrl-f`, `Ctrl-b` and the `Ctrl-w` keys. What the shell draws itself
follows the same rules:

- Settings > Desktop marks its rows (`ControlRow` around the notifications checkbox, and the
  socket, program and data directory paths, which `yy` copies); `j` and `k` go from one to
  the next, Enter and Space act on the checkbox. The page is in the settings route's pane.
- The link dialog, the telemetry question and `:restart`'s confirmation carry
  `aria-modal`, so only the engine's dialog keys are live while one is open: `j` `k` scroll
  it, `f` hints inside it (a disabled Open gets no label), `q` closes it as Escape does. The
  safe answer has the focus. No key gets round the link dialog's half-second wait: Open is
  disabled until then and its click is refused until the shown address is armed.
- `:restart` restarts the server an older version left running (the notice's button), from
  anywhere and after Later too. It asks first while sessions are at work in it, Cancel
  focused; with no older server it says so. Bound in `src/outdated.tsx`, declared in
  `src/commands.ts`. Settings > Desktop is `:settings desktop`, the engine's own command.
- The missing-program screen comes before the web app and has no Vim keys: the focus starts
  on Continue, and Escape continues too.

The web app adds Settings > Keyboard to its registry outside any feature;
`withDesktopFeature` keeps such pages when it rebuilds the registry with the desktop feature.

## What it does not do

No update check (there is no updater at all), no analytics, no crash reporting, no network
use of its own: the only connections are to the servers in the list (and ssh to the hosts in
it), plus the check the server dialog makes of an address before it is saved. The window may
call this app's commands, listen to events and set the webview zoom
(`src-tauri/capabilities/default.json`). The content security policy allows no remote
content, no inline script or style, and connections only to the shell (`connect-src ipc:`;
under `tauri dev` also the dev server's own WebSocket). The window cannot be navigated away
from the app's own page, and new windows are refused (`src-tauri/src/navigation.rs`); links
open in your browser instead (below). Every command checks its arguments: server lists
(addresses the app reaches, no control characters, bounded sizes), settings keys, ssh
destinations (no leading `-`, no spaces, control characters or `/`; ssh also gets `--` before
it), WebSocket addresses (`ws` or `wss`, no credentials, query or fragment), links, link ids
and message sizes.

### Links

Clicking a link in agent output (also a middle click, or Enter on it) hands it to the shell's
`open_link`; the page opens nothing itself. Agent output is untrusted, so the shell checks the
address again: only `http`, `https` and `mailto`; nothing with control characters, spaces,
invisible or direction-changing characters, or a user name or password in it; a `mailto` with
nothing but `subject`, `body`, `cc`, `bcc` and `to`. It opens the canonical form of the address
(a non-ASCII host in punycode, other non-ASCII percent-encoded). When the link's visible text
is not that address, or the host is not plain ASCII, the window first shows that exact address
(and its host) with the reason, Cancel focused (Tab stays in the dialog, Escape cancels, and
the focus goes back where it was); Open sends exactly the shown address back, and
the shell opens it only if it is still the canonical form, so the address shown is the address
opened. A link whose text is its own address opens at once.

### Network access

The page cannot open a connection itself: `connect-src ipc:` leaves it only the shell, and the
shell dials every server. It gives a full link only to a WebSocket address that is in the
saved list (`servers.json` as it is when the link opens). Any other address gets a check link,
which is what the server dialog needs to test an address before saving it: at most 4 messages
from the page, only `auth/pair/redeem` and `initialize`, 16 KiB in all, closed after 30 s
(`src-tauri/src/server_check.rs`). So nothing in the page can send a session, a prompt or a
file to a server that is not in the list.

Why not a policy that follows the list: Tauri fixes the content security policy when it builds
the app (a header on every page load, from `tauri.conf.json`) and has no way to change it while
the app runs; a policy added by the page itself could only be tightened, never follow a list
that grows, and the server dialog must reach an address before it is in the list.

What remains: anything that runs script in the page (which would take a flaw in the web app's
rendering of untrusted text first) can call `servers_save` to add an address and then reach it
with a full link, or put what fits in a handshake (a token field, a client name) into check
links, repeatedly. The list change is written to `servers.json` and shown on the Servers page,
but the shell does not ask you itself before an address is added.

## Layout

```
index.html, vite.config.ts   the window's page (built into dist/)
src/
  main.tsx                   entry: boots inside the shell, refuses to run elsewhere
  boot.tsx                   loads storage and info, the missing screen, mounts the web app
  host.ts                    the shell as the page sees it (the only Tauri imports)
  transport.ts               link transport over a channel: batching, order, close, size limit
  servers.ts                 local and ssh addresses, the web app's address options, connectorFor
  links.tsx                  links from agent output: open_link, the dialog showing the address
  wording.ts                 where servers and tokens are kept, for the web app's sentences
  storage.ts                 the web app's storage, kept by the shell
  attention.ts               status changes -> notifications, activity and the waiting count
  telemetry.tsx              the first-launch telemetry question
  feature.tsx, settings.tsx  the desktop feature and its settings page
  outdated.tsx, restart.tsx  the older-server notice, `:restart` and its confirmation
  commands.ts                the desktop's `:` commands (Vim keys)
  missing.tsx                the "program not found" screen
  test/                      fake shell, the page on a scripted server, fixtures
src-tauri/                   the Rust side: its own Cargo.toml and Cargo.lock
e2e/                         the end-to-end walk (WebDriver, sandbox, mock-agent scripts)
scripts/check-rust.sh        fmt, clippy, unit tests of the Rust side
scripts/build-app.sh         release build: agentcode, the Claude driver, the app
scripts/install.sh           per-user install; scripts/uninstall.sh removes it
scripts/e2e.sh               builds (debug) and runs the end-to-end walk on a virtual display
e2e/small-screens.ts         the web UI in a browser at phone sizes (see Checks and tests)
e2e/sidebar.ts               the sidebar, session titles and the directory field in a browser
e2e/machines.ts              two computers and git in a browser: Computers, Run on, Push
e2e/drag.py                  a drag with the virtual display's own pointer, for sidebar.ts
```

## Checks and tests

```sh
just check-pkg desktop                     # typecheck, Biome, Vitest, driver-name lint
clients/desktop/scripts/check-rust.sh      # Rust: fmt, clippy -D warnings, tests (needs WebKitGTK 4.1)
clients/desktop/scripts/e2e.sh             # the end-to-end walk; needs a virtual display's tools
pnpm --filter @agentcode/desktop tauri dev # run it, with the page from the vite dev server
```

The Rust side is not in the root Cargo workspace, because it needs WebKitGTK and other
system libraries the rest of the repository does not; `just check` does not build it.

- Rust (`cargo test` in `src-tauri`): the bridge against an in-process fake server (order,
  batches, refused messages, size limits, the server dying, reconnecting, closing, a page that
  went away); starting the local server (already running, two starters at once, after a
  crash, a server that exits during start, a timeout, no binary, the exact command line, the
  environment it is given); replacing a server an older version left running (asked once,
  only when idle, a busy one remembered until restarted, a program that fails, the exact
  command line); asking the login shell for its environment, with stand-in
  shells (what startup files set, output before the answer, a shell that never answers
  stopped with what it started, one whose output stays open, shells that cannot be asked);
  the server list and tokens with a fake credential store, its failure, a probe that hangs past
  its time limit, and the file fallback with its modes; what the list accepts; the bounded
  notification map; the binary lookup; the capability file and the content security policy.
- TypeScript (Vitest, jsdom): the link transport over a faked Tauri channel; every recorded
  scenario in `fixtures/` through a real `AgentClient` on that transport; storage under the
  web app's real `ServerList`; addresses; attention; the telemetry question; and the whole
  page booted against a fake shell (the server dialog with ssh addresses, notifications, the
  Desktop page). No test opens a window.
- The end-to-end walk (`scripts/e2e.sh`, not part of the ordinary checks): the built app on a
  virtual display (Xvfb), driven through WebKitWebDriver, against a real local server with the
  mock agent (`AGENTCODE_MOCK_DRIVER=1`), in a sandbox of temporary XDG directories, HOME and
  a private session bus with a stand-in notification server. It walks: connecting to "This
  computer" without a token, with a server already running there that says it was built
  long ago, which the app stops and replaces with its own; the started server having the login shell's environment (a
  stand-in shell in the sandbox); the telemetry question; a new session with no project yet,
  the project added by its directory in that dialog; the trust dialog on a
  project with its own `.agentcode/config.toml`; a session; a streamed reply; a permission
  request with a three-line command; a question; links in agent output (one whose text is its
  address opened at once, one whose text differs shown first and cancelled, a look-alike
  host shown in punycode and opened as such, all through a stand-in `xdg-open` that records
  what it was given; a `file:` link refused); a notification while the window is in the
  background, clicked, opening its session; a diff and its revert (checked on disk); the usage
  page; every settings page; an ssh address in the server dialog; the Servers page and the
  server dialog saying where tokens really are; a WebSocket server (a second `agentcode serve
  --listen` in the sandbox) added in the server dialog and connected through the shell, the
  page's own WebSocket refused by the policy, and a check link refusing anything but the
  handshake; the window refusing to leave the app's page; the data directory's mode (0700);
  the smallest window, with a request open; and a
  second launch that does not ask again. Screenshots of each step go to `e2e/output/`.
  It needs Xvfb, WebKitWebDriver, dbus-daemon, ImageMagick's `import`, git and Node 22.18+;
  python3 with PyGObject and GTK 3 for the notification step. `scripts/e2e.sh --no-build
  <app>` walks another build, the installed one for example.
- The web UI at small sizes (`node e2e/small-screens.ts`, after `pnpm --filter
  @agentcode/web build`): a real server serving `clients/web/dist`, a session with an open
  permission request, measured in WebKit's MiniBrowser (through WebKitWebDriver, on the
  sandbox's virtual display) at 320x568, 360x640, 390x844, 480x560 and 667x375 windows, and in
  headless Chrome (when installed; its profile in the sandbox, background networking off) at
  true phone viewports, 320x568 to 568x320: the conversation keeps at least a fifth of the
  height (60 to 120 px), the request at least 60 px, nothing is wider than the screen, and the
  prompt box is on screen (below 480 px of height, after scrolling the view). Screenshots go
  to `e2e/output/small-screens/`.
- The Vim keys (`node e2e/keys.ts`, after the same build): the same kind of server and
  browser. After the page is connected every step is done with keys alone, sent as a person
  presses them (but for one click, below). Twenty-seven steps, in modules under `e2e/keys/`:
  the bottom line, `g,` `gu` `Ctrl-o`, the command line and its completion, scrolling, the
  help, hint mode; the Agents page, projects added through the directory field, a session
  started from a project's page, `gn`, the sidebar (reached with the key towards its side),
  `]s` `[s` `Ctrl-^` and the switcher, folding, settings, and the sidebar's side (`:sidebar
  left` and back, measured); trusting a project with `:trust`, a permission request answered
  with `a`, the conversation's cursor, `gd` to a turn's changes and `]c` in its diff,
  `:revert`, the usage tab and `:usage`; a 30-turn conversation (`gg`, `12G`, `]]`, counts,
  `Ctrl-d`, `zz`, and `G` following the next reply) measured against the real layout; the
  prompt as a Vim editor (its block cursor, a motion and an operator, undo, a Visual
  selection, the repeat, `:` to the app's command line and back, Enter in NORMAL sending the
  edited text, `u` bringing a sent prompt back, `/` searching and coming back in NORMAL,
  `Ctrl-c`); the prompt for someone who never presses Esc (a click is INSERT; select all,
  typing over a selection, undo and copy as in a text box); `:theme`, and the switch off and
  on. The desktop walk itself has two steps for what only the app can show: the prompt
  editor's styles under the app's content security policy, with `Ctrl-q` and `Ctrl-w k`
  (`e2e/editor-in-app.ts`), and Settings > Keyboard being there, `Ctrl-f`, `Ctrl-b` and
  `Ctrl-w` reaching the page, and `:restart` answering (`e2e/keys-in-app.ts`).
- The sidebar, the session titles and the directory field (`node e2e/sidebar.ts`, after the
  same build): the same kind of server and browser, with three directories in the sandbox's
  home. Seventeen steps: the sidebar on the right of the main area, a project's name drawn
  larger than a session's title in a bar at least 32 px tall, and a click on the bar's empty
  part (not on the name) opening the project's page; the directory field's suggestions (the
  home directory once `~/` is typed in the one field, the
  git and "already a project" marks, Escape, Tab, Down and Enter, the next level, Enter adding
  the project with `~/`); a session started from a project's page by a prompt and Enter,
  named by that prompt, and the agent it used offered there next time; a session named by
  the mock agent's `session_title`; a project collapsed, counted and still collapsed after a
  reload; "Move down" and the order kept by the server; a session renamed, archived and
  unarchived in its project's settings (reached from the project's menu); a project archived
  and unarchived in Settings > Projects; a heading
  dragged above the first project with the display's own pointer (`e2e/drag.py`, through the
  X test extension: the WebDriver's pointer starts a drag in WebKitGTK that it cannot drop);
  and at a phone's width the drawer's menus and the suggestions fitting the screen.
  Screenshots go to `e2e/output/sidebar/`. Needs python3 with libX11 and libXtst as well.
- Two computers and git (`node e2e/machines.ts`, after the same build): the same browser
  against two servers in the sandbox, the second in directories of its own. `ssh` is a
  script (`AGENTCODE_SSH`) that runs the given command with the second server's
  environment, the repository's remote is a bare repository in the sandbox, and `gh` is a
  script (`[projects] gh`) that makes one more; the sandbox also puts stand-ins that fail
  for `gh` and `ssh` first on `PATH`, so no walk runs the real ones. Eleven steps: no
  server switcher in the title bar and Settings > Connection; a computer added by its SSH
  host in Settings > Computers; a host that does not answer showing what `ssh` said, and
  removed after a question; a repository's address in the one new-project field cloned to
  `~/code`; "Run on" beside the agent and a session on this computer; the other computer
  chosen, the repository cloned there first, and both checkouts under one bar; Push saying
  what there is to do, its dialog listing the file to commit and taking the message, and
  the push from the other computer; "Push after every turn" pushing when a turn ends; the other computer lost (its
  session dimmed, "devbox is not connected.") and back; and a name making `~/code/<name>`
  with a private GitHub repository through `gh`. Screenshots go to `e2e/output/machines/`.

## Known limits

- Linux is the platform this was built and walked on. macOS should build (Unix socket and
  child-process transports are Unix), but has not been run; there a notification shows
  without a click action. Windows is not supported.
- Clicking a notification needs a notification server that supports actions (GNOME, KDE,
  dunst, mako do).
- Notifications and the waiting count follow the server the window is connected to.
- A server reached over ssh cannot answer a password prompt: use keys or an agent.
- The server gets your login shell's environment only when the app starts it and the shell
  can be asked (see "The environment the server gets"). Otherwise agents that are on a
  `PATH` only your shell sets up show as not installed; the new-session dialog shows the
  server's reason under each, and `server.log` says why the shell was not used.
- "This computer" is added back on the next start if it was removed.
- A Debian or RPM package does not install the Claude driver (see "Other bundle formats").
- A link opens through `xdg-open` (Linux) or `open` (macOS); on a desktop with neither, the
  window says it could not start it.
- A check link that outlives its 30 s is closed without a close event to the page (the web
  app's own check gives up after 16 s).
- Under `tauri dev` the policy also allows the dev server's WebSocket
  (`ws://localhost:5174`); a release build allows only the shell.

## Swapping the shell

The shell is kept small so another one (Electron, say) is a few days' work. The page talks to
the shell only through `Host` in `src/host.ts`: `invoke(command, args)`, `channel(onmessage)`
and `listen(event, handler)`, with these commands and events:

| Command                          | Arguments                                                                                           | Answer                                                                                                                  |
| -------------------------------- | --------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------- |
| `desktop_info`                   |                                                                                                     | `DesktopInfo` (`src/context.ts`)                                                                                        |
| `servers_load` / `servers_save`  | `{ list }`                                                                                          | `{ servers: [{id, name, url, token?}], currentId }`                                                                     |
| `settings_load` / `settings_set` | `{ key, value \| null }`                                                                            | `{ [key]: value }`                                                                                                      |
| `link_open`                      | `{ target: {kind: "local"} \| {kind: "ssh", host} \| {kind: "web_socket", url}, onEvent: channel }` | link id; then `{type: "message", text}` … `{type: "closed", by, reason}` on the channel                                 |
| `link_send`                      | `{ id, messages: string[] }`                                                                        |                                                                                                                         |
| `link_close`                     | `{ id }`                                                                                            |                                                                                                                         |
| `notify`                         | `{ note: {title, body, serverId, sessionId} }`                                                      | whether it was shown                                                                                                    |
| `set_attention`                  | `{ waiting, running }`                                                                              |                                                                                                                         |
| `open_link`                      | `{ url, text, confirmed }`                                                                          | `{kind: "opened", url}` or `{kind: "confirm", url, host, reasons}` (show `url`, then ask again with it and `confirmed`) |
| event `agentcode://open-session` | `{ serverId, sessionId }`                                                                           |                                                                                                                         |

To swap Tauri for another shell:

1. Write a `Host` for it (an Electron preload exposing `ipcRenderer.invoke` and a
   `MessagePort` per link, for example) and pass it to `boot` in `main.tsx`.
2. Reuse the Rust core, which knows nothing about Tauri: `bridge`, `local`, `target`,
   `store`, `binary`, `external` and `server_check` take plain values and an `EventSink`. Either keep them as a small
   helper process the new shell talks to over stdio, or port them to the new shell's language.
3. Replace `commands.rs`, `notify.rs` (notifications, tray, badge) and `lib.rs` (window,
   page reloads) with the new shell's equivalents, and `tauri.conf.json`,
   `capabilities/`, `build.rs` and `scripts/build-app.sh` with its packaging.

Nothing in `clients/web` changes.
