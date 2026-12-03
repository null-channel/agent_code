//! `ac-fixtures-gen`: records every scenario into `fixtures/`.
//!
//! ```text
//! ac-fixtures-gen [--out DIR] [--check]
//! ```
//!
//! `--out` defaults to the repository's `fixtures/`. `--check` writes
//! nothing and fails when the committed files differ from what the
//! generator produces.

use std::path::PathBuf;
use std::process::ExitCode;

fn usage() -> ExitCode {
    eprintln!("usage: ac-fixtures-gen [--out DIR] [--check]");
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let mut out: Option<PathBuf> = None;
    let mut check = false;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--out" => match args.next() {
                Some(d) => out = Some(PathBuf::from(d)),
                None => return usage(),
            },
            "--check" => check = true,
            "-h" | "--help" => {
                let _ = usage();
                return ExitCode::SUCCESS;
            }
            _ => return usage(),
        }
    }
    let dir = out.unwrap_or_else(ac_fixtures::fixtures_dir);
    if check {
        match ac_fixtures::generate::check_dir(&dir) {
            Ok(p) if p.is_empty() => ExitCode::SUCCESS,
            Ok(p) => {
                eprintln!("fixtures are out of date (run `just gen`):");
                for line in p {
                    eprintln!("  {line}");
                }
                ExitCode::FAILURE
            }
            Err(e) => {
                eprintln!("ac-fixtures-gen: {e}");
                ExitCode::FAILURE
            }
        }
    } else {
        match ac_fixtures::generate::write_all(&dir) {
            Ok(names) => {
                eprintln!(
                    "ac-fixtures-gen: {} files in {}",
                    names.len(),
                    dir.display()
                );
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("ac-fixtures-gen: {e}");
                ExitCode::FAILURE
            }
        }
    }
}
