//! Whether an agent's command line depends on the directory it starts in.
//!
//! Drivers that run a program for an agent read it from the agent's
//! `command` setting (a list, program first, or one string) and resolve a
//! relative path against the directory they are given: a session's own
//! directory when it opens, the directory a probe is given when it checks.
//! A command line that names a relative path (`./bin/agent`, `bin/agent`,
//! or an argument such as `./agent.py`) is therefore a different program in
//! each directory. A bare program name (`gemini`) is looked up on `PATH`
//! and an absolute path is the same everywhere: neither is relative here.
//!
//! Arguments cannot be told apart from file names in general, so these
//! count as naming a file in the directory: an argument written as a
//! relative path (`./x`, `../x`, also as `--flag=./x`); one whose name ends
//! in a script's extension (`agent.py`, `dist/agent.js`); the script an
//! interpreter (`python3`, `node`, `sh`, ...) is given (`sh bin/agent`) and
//! the module `python -m` runs. The same goes for a driver's separate
//! `args` list. Anything else is left alone, so options and values such as
//! `--model a/b` keep an agent checkable.

use std::path::{Component, Path};

use serde_json::{Map, Value};

/// The settings key naming an agent's command line.
pub const COMMAND_KEY: &str = "command";

/// True for a path that names a place relative to some directory: neither
/// absolute nor a bare name (a bare name is looked up on `PATH`).
fn is_relative_path(word: &str) -> bool {
    let p = Path::new(word);
    if word.is_empty() || p.is_absolute() {
        return false;
    }
    let mut parts = p.components();
    !matches!(
        (parts.next(), parts.next()),
        (Some(Component::Normal(_)), None)
    )
}

/// The settings key some drivers read extra arguments from.
pub const ARGS_KEY: &str = "args";

/// Extensions of files an interpreter runs: an argument ending in one names
/// a script, found relative to the directory the program starts in.
const SCRIPT_EXTENSIONS: &[&str] = &[
    "py", "pyw", "js", "mjs", "cjs", "ts", "mts", "cts", "jsx", "tsx", "sh", "bash", "zsh", "fish",
    "rb", "pl", "php", "lua", "jar",
];

/// Programs whose first operand is a script file (or, for `-m`, a module
/// looked up in the directory they start in).
const INTERPRETERS: &[&str] = &[
    "sh", "bash", "dash", "zsh", "ksh", "fish", "node", "nodejs", "ruby", "perl", "php", "lua",
];

/// Options of an interpreter after which the code is given inline: no
/// script file follows.
const INLINE_CODE: &[&str] = &["-c", "-e", "--eval", "-p", "--print"];

/// True for an argument written as a relative path explicitly (`./x`,
/// `../x`).
fn is_explicit_relative(arg: &str) -> bool {
    arg == "." || arg == ".." || arg.starts_with("./") || arg.starts_with("../")
}

/// True for an argument naming a script by a relative path: its last part
/// ends in a script's extension, and it is neither absolute, an option nor
/// a URL.
fn is_relative_script(arg: &str) -> bool {
    if arg.starts_with('-') || arg.contains("://") || Path::new(arg).is_absolute() {
        return false;
    }
    Path::new(arg)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| SCRIPT_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

/// The relative part of one argument, when it has one.
fn relative_arg(arg: &str) -> Option<String> {
    let value = match arg.split_once('=') {
        Some((flag, value)) if flag.starts_with('-') => value,
        _ => arg,
    };
    (is_explicit_relative(value) || is_relative_script(value)).then(|| arg.to_owned())
}

/// True for an interpreter's program name (`python3.12` too).
fn is_interpreter(program: &str) -> bool {
    let name = Path::new(program)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(program);
    INTERPRETERS.contains(&name) || name.starts_with("python")
}

/// The script (or `-m` module) an interpreter is given, when it is not
/// given by an absolute path.
fn interpreter_operand(args: &[String]) -> Option<String> {
    let mut args = args.iter();
    while let Some(a) = args.next() {
        if a == "-m" {
            return Some(args.next().map_or_else(|| a.clone(), |m| format!("-m {m}")));
        }
        if INLINE_CODE.contains(&a.as_str()) || a == "--" {
            return None;
        }
        if a.starts_with('-') {
            continue;
        }
        return (!Path::new(a).is_absolute()).then(|| a.clone());
    }
    None
}

/// The part of `settings`' command line that is relative (see the module
/// docs), when there is one. A command given as one string is read both as
/// one program and as words split on whitespace, as drivers differ in which
/// they do; relative either way counts.
pub fn relative_command(settings: &Map<String, Value>) -> Option<String> {
    let strings = |a: &Vec<Value>| -> Vec<String> {
        a.iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect()
    };
    let mut words: Vec<String> = match settings.get(COMMAND_KEY) {
        Some(Value::String(s)) => {
            if is_relative_path(s.trim()) {
                return Some(s.clone());
            }
            s.split_whitespace().map(str::to_owned).collect()
        }
        Some(Value::Array(a)) => strings(a),
        _ => Vec::new(),
    };
    let extra = match settings.get(ARGS_KEY) {
        Some(Value::Array(a)) => strings(a),
        _ => Vec::new(),
    };
    if let Some(rel) = extra.iter().find_map(|a| relative_arg(a)) {
        return Some(rel);
    }
    if words.is_empty() {
        return None;
    }
    let program = words.remove(0);
    if is_relative_path(&program) {
        return Some(program);
    }
    words.extend(extra);
    if let Some(rel) = words.iter().find_map(|a| relative_arg(a)) {
        return Some(rel);
    }
    if is_interpreter(&program) {
        return interpreter_operand(&words);
    }
    None
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn rel(v: Value) -> Option<String> {
        let mut m = Map::new();
        m.insert(COMMAND_KEY.into(), v);
        relative_command(&m)
    }

    #[test]
    fn relative_programs_and_arguments_are_found() {
        assert_eq!(
            rel(json!(["./bin/agent", "--acp"])).as_deref(),
            Some("./bin/agent")
        );
        assert_eq!(rel(json!(["bin/agent"])).as_deref(), Some("bin/agent"));
        assert_eq!(rel(json!(["../agent"])).as_deref(), Some("../agent"));
        assert_eq!(
            rel(json!(["python", "./agent.py"])).as_deref(),
            Some("./agent.py")
        );
        assert_eq!(
            rel(json!("./agent --acp")).as_deref(),
            Some("./agent --acp")
        );
        assert_eq!(rel(json!("node ./x.js")).as_deref(), Some("node ./x.js"));
    }

    /// Scripts named without `./`, an interpreter's script and module, a
    /// relative path given to an option, and a driver's separate `args`.
    #[test]
    fn scripts_and_interpreter_operands_are_relative() {
        let cases = [
            (json!(["python3", "agent.py"]), "agent.py"),
            (json!(["node", "dist/agent.js", "--acp"]), "dist/agent.js"),
            (json!(["deno", "run", "agent.ts"]), "agent.ts"),
            (json!(["sh", "bin/agent"]), "bin/agent"),
            (json!(["/usr/bin/bash", "-x", "run-agent"]), "run-agent"),
            (json!(["python3.12", "-u", "-m", "agent"]), "-m agent"),
            (
                json!(["my-agent", "--config=./agent.toml"]),
                "--config=./agent.toml",
            ),
            (json!("python3 agent.py --acp"), "agent.py"),
        ];
        for (command, want) in cases {
            assert_eq!(rel(command.clone()).as_deref(), Some(want), "{command}");
        }
        let mut m = Map::new();
        m.insert(COMMAND_KEY.into(), json!("codex"));
        m.insert(ARGS_KEY.into(), json!(["app-server", "./x.toml"]));
        assert_eq!(relative_command(&m).as_deref(), Some("./x.toml"));
    }

    /// Options, values and inline code keep an agent checkable.
    #[test]
    fn options_values_and_inline_code_are_not_relative() {
        for command in [
            json!(["gemini", "--model", "google/gemini-pro", "--acp"]),
            json!(["my-agent", "--url", "https://example.org/a.js"]),
            json!(["sh", "-c", "exec my-agent --acp"]),
            json!(["node", "-e", "require('x')"]),
            json!(["python3", "/opt/agent/agent.py"]),
            json!(["npx", "@acme/agent", "--acp"]),
            json!(["node"]),
        ] {
            assert_eq!(rel(command.clone()), None, "{command}");
        }
    }

    #[test]
    fn bare_names_and_absolute_paths_are_not_relative() {
        assert_eq!(rel(json!(["gemini", "--acp"])), None);
        assert_eq!(rel(json!(["/usr/bin/agent", "-c", "a=1"])), None);
        assert_eq!(rel(json!("my-agent --acp")), None);
        assert_eq!(rel(json!("/opt/agent --acp")), None);
        assert_eq!(rel(json!([])), None);
        assert_eq!(rel(json!(3)), None);
        assert_eq!(relative_command(&Map::new()), None);
    }
}
