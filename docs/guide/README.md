# agentcode user guide

agentcode is a server that runs coding agents where your code lives. One
program, `agentcode`, is the server, the command-line interface and the
bridge that editors start. The server keeps sessions, checkpoints and usage
numbers; the Neovim plugin, the command line, the web UI and the desktop app
attach to it.

This guide describes what the software does today. Read the chapters in
order the first time; later, use them as a reference.

| Chapter | What it covers |
|---------|----------------|
| [1. Installing and building](01-install.md) | What you need, building from source, checking the result with `agentcode doctor`, starting and stopping the server |
| [2. A first session in Neovim](02-neovim.md) | Installing the plugin with lazy.nvim, the panel, prompting, approvals, interrupting, reviewing and reverting, switching model and mode, a project's own configuration |
| [3. The command-line program](03-cli.md) | Every command, with an example and the shape of its output; exit statuses |
| [4. Configuration](04-configuration.md) | Every table and key in `config.toml`, including `[permissions]`, what is read from a project, environment variables, and where data, logs and the socket live |
| [5. Agents](05-agents.md) | The built-in agents and what each needs, where an agent comes from, agent files, permission rules (in agent files, your `config.toml` and a project's) and the order they are checked in, modes, ACP agents, model providers for the native agent |
| [6. Writing your own driver](06-drivers.md) | A driver in TypeScript with the driver SDK, and the stdio driver protocol for other languages |
| [7. Remote use](07-remote.md) | Listening on the network, limits before a client authenticates, tokens and scopes, pairing, TLS, plaintext on a VPN, SSH, the servers file, private files, reconnecting |
| [8. Usage numbers and telemetry](08-usage-and-telemetry.md) | What each usage number means, cost labels, `agentcode usage` and export; telemetry, off by default |
| [9. Troubleshooting](09-troubleshooting.md) | The problems a first-time user hits, the message you see, and the fix |
| [10. A project's own configuration, and trusting it](10-project-trust.md) | What a repository's `.agentcode/` may define, reading the preview and its permission rules, trusting exactly what was shown, `untrust`, what happens when the files change while you work, what trust covers for Claude and what it does not protect against, doing it all from Neovim and the web UI, and when to trust a project |
| [11. The keyboard in the web UI and the desktop app](11-keyboard.md) | The Vim keys: turning them off, the bottom line, a session without the pointer, modes, panes and the cursor, counts, the `:` command line, hint mode, every key and command by screen, the safety rules for answering requests, what a browser keeps for itself |
| [12. Other computers and git](12-computers-and-git.md) | Adding a computer your server reaches over SSH and what must be true of it, a project from a name or a repository, one project for every copy of a repository, choosing where a session runs, the Push button, pushing after every turn, pull requests, and what is not there yet |

[`examples/`](examples/) holds the example programs from chapters 5 and 6:
a minimal ACP agent (`echo_acp.py`), a driver in Python (`hello_driver.py`)
and a driver in TypeScript (`hello-driver/`).

The Neovim plugin has its own [README](../../clients/nvim/README.md) and a
full manual in [`clients/nvim/doc/agentcode.txt`](../../clients/nvim/doc/agentcode.txt)
(`:help agentcode` inside Neovim). Chapter 2 is a walk-through; the manual is
the reference. The web UI's [README](../../clients/web/README.md) says how to
build it and serve it with `agentcode serve --web`. Chapter 11 is about
using it, and the desktop app, from the keyboard.

Chapter 10 should be read before you trust any project: it is about letting a
repository's files decide which programs the server runs as you, and what
the native agent may do there without asking.

## Words used in this guide

- **Server**: the `agentcode serve` process. It owns all state and runs the
  agents. One runs per user per machine.
- **Client**: anything that talks to the server: the Neovim plugin, the
  command-line program, the web UI.
- **Driver**: the code that knows how to run one kind of agent program
  (Codex, Claude, any ACP agent, the built-in native loop, or your own).
- **Agent**: what you pick when you start a session: a driver plus its
  settings. `codex` and `claude` are agents; a file `reviewer.md` you write is
  another.
- **Project**: a directory the server knows about. A session belongs to one
  project and one agent. A project can carry its own agent definitions and
  permission rules in `.agentcode/`, which the server ignores until you
  **trust** the project ([chapter 10](10-project-trust.md)).
- **Session**: one conversation with an agent. It is made of **turns**: you
  send a prompt, the agent works, the turn ends.
- **Checkpoint**: a snapshot of the project's files that the server takes
  before and after each turn, so you can compare and revert. Needs a git
  repository.
