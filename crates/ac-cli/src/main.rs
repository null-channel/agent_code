//! `ac-cli`: the `agentcode` binary. One binary is the daemon (`serve`), the
//! stdio bridge (`connect --stdio`) and the command-line interface.
//!
//! Owner: A3 (see `docs/build-plan.md` and `AGENTS.md`).
//! Governed by: `docs/clients.md` section 1; `docs/architecture.md` section 8 (D1, D14).
//!
//! This is a skeleton created by work package F1. It only answers `--version`.
//! A3 replaces the hand-rolled argument handling below with a real parser.

use std::process::ExitCode;

const NAME: &str = "agentcode";
const VERSION: &str = env!("CARGO_PKG_VERSION");

fn version_line() -> String {
    format!("{NAME} {VERSION}")
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--version" | "-V") => {
            println!("{}", version_line());
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!(
                "{} (pre-alpha skeleton): only --version is implemented",
                version_line()
            );
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn version_line_names_binary_and_version() {
        assert_eq!(
            super::version_line(),
            format!("agentcode {}", env!("CARGO_PKG_VERSION"))
        );
    }
}
