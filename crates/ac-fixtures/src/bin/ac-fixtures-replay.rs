//! `ac-fixtures-replay`: plays one client's side of a recorded transcript
//! on stdin and stdout, as a stand-in for `agentcode connect --stdio`.
//!
//! ```text
//! ac-fixtures-replay <scenario|file.jsonl> [--client LABEL] [--realtime]
//!                    [--speed FACTOR] [--cut-at MARK] [--no-wait]
//!                    [--fixtures DIR]
//! ```
//!
//! Exit status: 0 when the transcript played to its end (or to the cut
//! mark, or to a server close), 1 when the client sent something the
//! transcript did not expect or closed its input early, 2 on bad usage.
//! Problems are reported on stderr.

use std::io::{BufReader, stdin, stdout};
use std::path::PathBuf;
use std::process::ExitCode;

use ac_fixtures::{Pace, ReplayOptions};

const USAGE: &str = "usage: ac-fixtures-replay <scenario|file.jsonl> [--client LABEL] [--realtime] [--speed FACTOR] [--cut-at MARK] [--no-wait] [--fixtures DIR]";

fn usage(msg: &str) -> ExitCode {
    if !msg.is_empty() {
        eprintln!("ac-fixtures-replay: {msg}");
    }
    eprintln!("{USAGE}");
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let mut target: Option<String> = None;
    let mut opts = ReplayOptions::default();
    let mut realtime = false;
    let mut speed = 1.0_f64;
    let mut dir: Option<PathBuf> = std::env::var_os("AC_FIXTURES_DIR").map(PathBuf::from);
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--client" => opts.client = args.next(),
            "--realtime" => realtime = true,
            "--speed" => match args.next().and_then(|s| s.parse().ok()) {
                Some(s) => {
                    speed = s;
                    realtime = true;
                }
                None => return usage("--speed needs a number"),
            },
            "--cut-at" => opts.cut_at = args.next(),
            "--no-wait" => opts.wait_for_eof = false,
            "--fixtures" => dir = args.next().map(PathBuf::from),
            "-h" | "--help" => {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            s if s.starts_with('-') => return usage(&format!("unknown option {s}")),
            s => target = Some(s.to_owned()),
        }
    }
    let Some(target) = target else {
        return usage("no scenario given");
    };
    if realtime {
        opts.pace = Pace::Realtime { speed };
    }
    let dir = dir.unwrap_or_else(ac_fixtures::fixtures_dir);
    let transcript = match ac_fixtures::load(&dir, &target) {
        Ok(t) => t,
        Err(e) => return usage(&e.to_string()),
    };
    let input = BufReader::new(stdin().lock());
    match ac_fixtures::replay(&transcript, &opts, input, stdout().lock()) {
        Ok(_) => ExitCode::SUCCESS,
        Err(
            e @ (ac_fixtures::ReplayError::NoClient(_) | ac_fixtures::ReplayError::NoMark { .. }),
        ) => usage(&e.to_string()),
        Err(e) => {
            eprintln!("ac-fixtures-replay: {}: {e}", transcript.header.scenario);
            ExitCode::FAILURE
        }
    }
}
