# agentcode

A coding-agent server that runs where your code lives, with thin clients that
attach to it: a Neovim plugin, a web UI, a desktop app and a CLI. One Rust
daemon drives existing agent harnesses (Codex, Claude, anything that speaks
ACP) and its own native agent loop behind one driver interface, keeps
sessions, worktrees and checkpoints on the server, and shows simple local
usage numbers. Telemetry is off unless you turn it on.

`agentcode` is a working name.

## Status

Pre-alpha, under construction. Nothing here is usable yet.

## Where to look

- [`docs/`](docs/) holds the design: start with
  [`docs/architecture.md`](docs/architecture.md).
- [`AGENTS.md`](AGENTS.md) explains the repository layout, who owns what, and
  how to check your work.

## Building

Needs the Rust toolchain pinned in `rust-toolchain.toml`, Node 22.12 or newer,
pnpm, [`just`](https://github.com/casey/just), ripgrep and Neovim 0.11 or
newer.

```sh
just check     # format checks, lints and tests for everything
just fmt       # format everything
```

## License

Apache-2.0. See [`LICENSE`](LICENSE).
