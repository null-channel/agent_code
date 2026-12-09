# Status

Last updated 2026-12-08. Pre-alpha. This page says what exists, how each part
was checked, and what is not done. It is the honest counterpart to the design
documents, which describe intent.

## What exists

| Part | Where | State |
|------|-------|-------|
| Protocol contract | `crates/ac-protocol`, `schema/`, `packages/protocol` | Built. Reviewed independently twice before anything was built on it. |
| Server | `crates/ac-server`, `ac-store`, `ac-net`, `ac-workspace`, `ac-usage`, `ac-telemetry` | Built. Sessions, sync, checkpoints and revert, usage, opt-in telemetry, tokens and pairing, project trust. |
| Command-line program | `crates/ac-cli` | Built. `serve`, the stdio bridge, `run`, listings, usage, telemetry, tokens, `doctor`, project trust. |
| Agents | `ac-driver-codex`, `drivers/claude` with `ac-driver-ext`, `ac-driver-acp`, `ac-agent` with `ac-llm` and `ac-tools` | Built. See "Not verified" below. |
| Neovim plugin | `clients/nvim` | Built. The first-class client. |
| Web UI | `clients/web`, `packages/client` | Built. |
| Desktop app | `clients/desktop` | A Tauri shell around the web UI. Launched on a virtual display by its builder and again by an independent reviewer, with a 23-step automated walk (connect, the started server's environment, a first project added from the new-session dialog, trust, session, streamed reply, approval, revert, settings, links). Per-user install and uninstall scripts; see its README. Installed and opened once on a real desktop session. |
| User guide | `docs/guide/` | Written against the code and the real binary. |
| Other computers and git | `crates/ac-server/src/relay`, `crates/ac-workspace`, every client | Built 2026-12-08 from `docs/machines-and-git.md`. One server lists the projects and sessions of the computers it reaches over SSH beside its own; a project can be made from a name or a repository; projects with the same `origin` are one project; a session is started on any connected computer, cloning there first; a session's work is pushed by a button, after every turn, or into a pull request. In the app, the command line and Neovim. Guide chapter 12. |

About 144,000 lines of Rust, 73,000 of TypeScript and 19,000 of Lua, tests
included.

## How it was checked

- `just check` passes on the merged tree: formatting, lints with warnings
  denied, 1,414 Rust tests, 1,182 TypeScript tests, and the Neovim plugin's 212
  unit tests and 38 end-to-end tests. The desktop app's own Rust tests and its
  walk-through on a virtual display run separately.
- Two tests failed once each during the build and were fixed at the cause,
  not retried: a server test whose client timed out on a paused clock while
  a storage thread was still working (then 120 passes under load), and a web
  test that read a banner before the page had filled it in.
- The desktop app was launched on a virtual display by its builder and again
  by an independent reviewer, and has an automated walk-through that drives
  the real app: connect, add a project, trust it, run a session, approve a
  command, revert, settings, open a link.
- The first launch on a real desktop session found two problems the virtual
  display could not. Started from a launcher, the app had a bare `PATH`, so
  the server it started reported Claude as not installed and ran a different
  copy of Codex than the terminal's; the app now starts the server with the
  login shell's environment, and the walk checks that. And the new-session
  dialog said to add a project first with no way to do it there; it now takes
  the project's directory in place and shows why an agent cannot be started.
- Installing the program on the build machine showed that the plugin's unit
  suite ran `agentcode` from `PATH` (a test left the bridge command at its
  default), which started a real server in the person's own directories.
  The suite now has directories of its own and a stand-in that only fails,
  and the full check was run with a recording stand-in first on `PATH`:
  nothing else calls the installed program.
- The trust preview is the same in all three places it can be answered (the
  command line, Neovim, the web UI and so the desktop app): the project's
  rules and each agent's own, those that allow without asking first, a
  warning for an agent that does not ask, and a plain statement when the
  server could not read a rule and so does not list it.
- The Neovim end-to-end tests drive the real binary from headless Neovim:
  real plugin, real bridge, real server, with a scripted mock agent.
- The web UI was walked through in headless Chrome against a real server at
  desktop and phone widths.
- Session titles, the sidebar's folders and menus and the directory field
  (docs/sessions-and-projects.md) have a walk of their own in the desktop
  app's browser engine against a real server with the mock agent
  (`clients/desktop/e2e/sidebar.ts`, 17 steps): the sidebar on the right of
  the main area, a project's name larger than a session's title, a click on
  the empty part of a project's bar opening its page, suggestions and completion
  while typing a directory, a session started from its project's page on a
  model and effort picked there, named by its first prompt and then by the
  agent, folding, reordering by menu and by a real pointer drag,
  renaming, archiving and unarchiving, and the same at a phone's width. An
  independent review of the server and driver side found six problems, among
  them that the Claude bridge read the SDK's session title from the wrong
  field; five were fixed and one cosmetic note was left.
- The Vim keys of the web UI and the desktop app (docs/keyboard.md; the
  guide's chapter 11) have a walk in the desktop app's browser engine that
  uses the keyboard alone once the page is connected
  (`clients/desktop/e2e/keys.ts`, 27 steps; one step uses one click): the
  bottom line, the command line and its completion, hint mode, the help,
  adding projects, starting sessions, the sidebar on either side, moving
  between sessions, the switcher, settings, trusting a project, a permission
  request answered with `a`, a turn's diff, a revert, usage, a 30-turn
  conversation whose rows are not all drawn, the prompt as a Vim editor
  (motions, an operator, undo, Visual mode, the repeat, `:`, `/`, sending
  from NORMAL), and the same prompt used as a plain text box by someone who
  never presses Esc. The desktop app's own walk checks, in the real window,
  the keys a browser keeps for itself (`Ctrl-f`, `Ctrl-b`, `Ctrl-w`,
  `Ctrl-q`), `:restart`, and that the prompt editor is styled under the
  app's content security policy. That walk found that the mode was lost
  when the focus came back from the editor's search line; fixed, with a
  test. Checked only by unit tests in a simulated page, not in a browser:
  moving inside a request card and typing a note, the half-second guard
  holding a key back, a question answered from the keyboard, `yy` and `"+y`
  reaching the real clipboard, images pasted or dropped into the prompt
  editor, an input method composing in it, and the keys of the phone-width
  drawer. No browser other than WebKit was tried, so which keys Chrome and
  Firefox keep for themselves is not confirmed by a run.
- A server left running by an older version is replaced by the desktop app
  when it starts: its walk begins with such a server on the socket (one that
  says it was built long ago) and checks that the app stopped it in order
  and started its own. The case where that server is busy (the notice and
  "Restart server") is tested in each layer, not end to end.
- Every package was reviewed by an agent that did not write it and was told to
  break it, and review findings were fixed and re-checked.
- Three security reviews of the merged tree found 17 problems, six of them
  high severity. All were fixed, and each fix was attacked again by an
  independent verifier. See [security-review-1.md](security-review-1.md).
  Project trust had its own security reviews in each round that touched it.

- Other computers and git (2026-12-08) were checked without a second
  machine, without the network and without GitHub. The server's tests join
  two servers in one process, and separately through a script standing in
  for `ssh`; repositories are local bare ones and `gh` is a script. The
  relay and git were then tested together (a repository cloned on the other
  server through this one, a session there pushed, the event coming back).
  A walk in a real browser against two real servers in a sandbox
  (`clients/desktop/e2e/machines.ts`, eleven steps) adds a computer, clones
  a repository here and on the other computer where a session starts, sees
  one bar for both, pushes from there by the button and after a turn, loses
  the computer and gets it back, and makes a project with a GitHub
  repository through the stand-in `gh`. The command line and Neovim have the
  same kind of end-to-end tests. The older walks (the keys, the sidebar,
  small screens, the desktop app's 23 steps) pass on the merged tree.
- Two faults were found by reading the relay before it was merged and
  fixed: a read-only client could have a project's own agent probed on
  another computer, and a closed connection kept its subscriptions there
  until the next event.

## Not verified

- **Other computers and git have met one real second computer, and only
  for connecting and listing.** On 2026-12-08 a real server added a real
  computer (Ubuntu 24.04, reached by a real `ssh`); it connected, and its
  project and sessions were listed with the local ones, grouped by
  repository. Not tried there or anywhere real: a session started on the
  other computer, a clone over the network with real credentials, a push,
  `gh repo create` and `gh pr create`, and a machine running an older
  agentcode. Expect surprises in what `ssh` and `git` print when they fail.

- The desktop app has been opened on one real desktop session (Arch Linux,
  zsh), and that before the two fixes above; otherwise only on a virtual
  display. Its reading of the login shell's environment was tested with
  stand-in shells and, by hand, against one real zsh setup; bash and fish
  setups, and shells it does not ask (nushell, PowerShell), were not tried.

- **No turn has been run against a real agent.** Codex and Claude are detected
  as installed and ready, but their drivers were tested only on hand-written
  transcripts of what those harnesses send. Expect mapping bugs on first use.
  The same holds for real ACP agents and for the native loop against a real
  model provider. Session titles are part of this: whether Codex accepts the
  driver's title request, whether Claude Code names the sessions it runs for
  the SDK, and whether the native agent's title request fits its output
  limit on a model that thinks first, are all unknown until a real session
  is started. A session keeps the title taken from its first prompt when the
  agent sends none.
- Linux only. Nothing has been built or run on macOS or Windows.
- The network listener's TLS path and a real ssh hop were not exercised end to
  end; only loopback WebSocket and a stand-in ssh were.
- `agentcode service` (systemd, launchd) was not run against a real service
  manager.
- Neovim 0.11 is supported in principle; the suite ran on 0.12 only. The
  Telescope, fzf-lua and snacks picker integrations have never run.

## Known limits

- Agents are not sandboxed by the operating system. What limits a running
  agent is its permission mode and rules. Rules on commands are a guard rail,
  not a sandbox; the guide says exactly what they do and do not cover.
- Project trust decides whether a repository's files may define agents and
  commands before you have looked at them. It does not protect against an
  agent you are already running with permission to run commands.
- Checking an agent starts its program. The server refuses to start a
  program for a check when it cannot tell that a session would start the same
  one (a relative command with no project directory), but that test is a
  heuristic: a tool that picks up code from its working directory, such as
  `npx`, can still behave differently in a check and in a session.
- In the desktop app, script running in the page could add a server address
  and connect to it. The page loads no remote content and renders agent output
  as text, so this needs a flaw elsewhere first; the app's README describes it.
- Using Neovim against a remote server means running Neovim on that machine.
- The Claude agent uses whatever your Claude Code is signed in with. Whether
  Anthropic is content for a tool like this to be used with a subscription
  sign-in has not been confirmed with them; the docs do not advertise it.
- The Claude agent's driver depends on Anthropic's Agent SDK, which is under
  Anthropic's own terms and is installed by your package manager, never
  bundled.

- A push runs on its session's actor: while it runs (two minutes at
  most) that session answers nothing else.
- What a computer last showed is kept in memory. After this server
  restarts, a computer that is away is listed without its projects and
  sessions until it is back.
- A failed automatic push is shown to the clients watching at the time. A
  client that opens the session later sees that there is work to push, not
  why the last push failed.
- Usage is each computer's own; the Usage page shows this server's.

## Not built

- The hosted relay and web service, and the telemetry receiver. They belong to
  a separate project. With no endpoint configured, telemetry sends nothing
  even when turned on.
- Operating-system sandboxing of agents.
- Editor-aware file access (a local Neovim driving a remote server).
- Terminals in the web UI.
- Installers and packages for distribution.
- Computers reached by WebSocket and token rather than SSH; a computer's
  own computers; creating a repository on a host other than GitHub; moving
  uncommitted work between computers.

## Open decisions

- Some choices in `docs/machines-and-git.md`, section 1, were made while
  designing and have not been confirmed. One to know about: a push commits
  every file changed in the session's directory that is not committed yet.
  In the app the Push dialog lists them first and takes the message; "Push
  after every turn", the command line and Neovim do it without asking. For
  a session started in place the commit lands on the branch that is checked
  out and also takes files changed there by hand.

- The name. `agentcode` is a placeholder in the binary, crate prefix, config
  paths and npm scope.
- Whether trust should be re-asked when a trusted project's files change
  outside a turn. Today the next turn carries a notice instead.
