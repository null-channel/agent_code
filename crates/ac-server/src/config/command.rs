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

/// True for an argument written as a relative path explicitly (`./x`,
/// `../x`); other arguments (`--acp`, `-c`, `a=1`) are left alone.
fn is_explicit_relative(arg: &str) -> bool {
    arg == "." || arg == ".." || arg.starts_with("./") || arg.starts_with("../")
}

/// The part of `settings`' command line that is relative (see the module
/// docs), when there is one. A command given as one string is read both as
/// one program and as words split on whitespace, as drivers differ in which
/// they do; relative either way counts.
pub fn relative_command(settings: &Map<String, Value>) -> Option<String> {
    let words: Vec<String> = match settings.get(COMMAND_KEY)? {
        Value::String(s) => {
            if is_relative_path(s.trim()) {
                return Some(s.clone());
            }
            s.split_whitespace().map(str::to_owned).collect()
        }
        Value::Array(a) => a
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        _ => return None,
    };
    let (program, args) = words.split_first()?;
    if is_relative_path(program) {
        return Some(program.clone());
    }
    args.iter().find(|a| is_explicit_relative(a)).cloned()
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
