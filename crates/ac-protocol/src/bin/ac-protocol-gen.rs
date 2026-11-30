//! Writes or checks the generated JSON Schema and TypeScript files.
//!
//! ```text
//! ac-protocol-gen --schema <dir> --ts <dir> [--check]
//! ```
//!
//! Without `--check` it writes every file and removes stale `.ts`/`.json`
//! files it does not produce from the output directories. With `--check` it
//! changes nothing and exits with status 1 when any file differs, is missing
//! or is stale.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use ac_protocol::codegen::{GeneratedFile, schema_files, typescript_files};

struct Args {
    schema: PathBuf,
    ts: PathBuf,
    check: bool,
}

fn parse_args() -> Result<Args, String> {
    let mut schema = None;
    let mut ts = None;
    let mut check = false;
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--schema" => schema = it.next().map(PathBuf::from),
            "--ts" => ts = it.next().map(PathBuf::from),
            "--check" => check = true,
            other => return Err(format!("unknown argument `{other}`")),
        }
    }
    Ok(Args {
        schema: schema.ok_or("missing --schema <dir>")?,
        ts: ts.ok_or("missing --ts <dir>")?,
        check,
    })
}

/// Files in `dir` with an extension the generator owns, which it did not
/// produce. `README.md` and other files are left alone.
fn stale_files(dir: &Path, produced: &[GeneratedFile]) -> std::io::Result<Vec<PathBuf>> {
    let keep: BTreeSet<&str> = produced.iter().map(|f| f.path).collect();
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Ok(out);
    };
    for e in entries {
        let p = e?.path();
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        let owned = name.ends_with(".ts") || name.ends_with(".json");
        if p.is_file() && owned && !keep.contains(name) {
            out.push(p);
        }
    }
    out.sort();
    Ok(out)
}

fn run(args: &Args) -> std::io::Result<bool> {
    let mut ok = true;
    for (dir, files) in [
        (&args.schema, schema_files()),
        (&args.ts, typescript_files()),
    ] {
        if !args.check {
            std::fs::create_dir_all(dir)?;
        }
        for f in &files {
            let path = dir.join(f.path);
            let current = std::fs::read_to_string(&path).ok();
            if current.as_deref() == Some(f.contents.as_str()) {
                continue;
            }
            if args.check {
                eprintln!("stale: {}", path.display());
                ok = false;
            } else {
                std::fs::write(&path, &f.contents)?;
                eprintln!("wrote {}", path.display());
            }
        }
        for p in stale_files(dir, &files)? {
            if args.check {
                eprintln!("not generated (remove it): {}", p.display());
                ok = false;
            } else {
                std::fs::remove_file(&p)?;
                eprintln!("removed {}", p.display());
            }
        }
    }
    Ok(ok)
}

fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("ac-protocol-gen: {e}");
            eprintln!("usage: ac-protocol-gen --schema <dir> --ts <dir> [--check]");
            return ExitCode::from(2);
        }
    };
    match run(&args) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => {
            eprintln!("generated files are out of date; run `just gen`");
            ExitCode::FAILURE
        }
        Err(e) => {
            eprintln!("ac-protocol-gen: {e}");
            ExitCode::from(2)
        }
    }
}
