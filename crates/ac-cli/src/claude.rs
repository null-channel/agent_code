//! Finding the Claude driver (the TypeScript bridge in `drivers/claude`).
//!
//! The bridge's main file is looked for, in order:
//!
//! 1. `bridge` in the `[drivers.claude]` table of `config.toml`;
//! 2. the `AGENTCODE_CLAUDE_BRIDGE` environment variable;
//! 3. next to this program: `<bin>/../lib/agentcode/driver-claude/main.mjs`,
//!    then `<bin>/driver-claude/main.mjs`;
//! 4. a source checkout: `drivers/claude/dist/main.mjs` in a directory
//!    above this program, or in the tree it was built from.
//!
//! The bridge runs under `node` (`node` in the same table, default `node`
//! on `PATH`). Nothing here reads Claude's own files or credentials.

use std::path::{Path, PathBuf};

use toml::Table;

/// The environment variable naming the bridge's main file.
pub const BRIDGE_ENV: &str = "AGENTCODE_CLAUDE_BRIDGE";

/// Where the bridge lives relative to a source checkout's root.
const CHECKOUT_MAIN: &str = "drivers/claude/dist/main.mjs";

/// How to run the bridge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaudeBridge {
    /// The Node program.
    pub node: String,
    /// The bridge's main file.
    pub main: PathBuf,
    /// Where `main` came from, for `doctor`.
    pub source: &'static str,
    /// Whether `main` exists.
    pub found: bool,
}

/// The command that builds the bridge in a source checkout.
pub const BUILD_COMMAND: &str = "just build";

impl ClaudeBridge {
    /// The command the ext host runs.
    pub fn command(&self) -> Vec<String> {
        vec![self.node.clone(), self.main.to_string_lossy().into_owned()]
    }

    /// What to tell the person when the bridge's main file does not exist
    /// (looked at now, so building it while the server runs is noticed), or
    /// `None` when it does.
    pub fn missing(&self) -> Option<String> {
        if self.main.is_file() {
            return None;
        }
        Some(format!(
            "the Claude driver is not built: {} does not exist; build it with `{BUILD_COMMAND}` \
             in the agentcode source checkout, or set {BRIDGE_ENV} or [drivers.claude] bridge \
             to its main.mjs",
            self.main.display()
        ))
    }
}

fn table(other: &Table) -> Option<&Table> {
    other
        .get("drivers")
        .and_then(toml::Value::as_table)
        .and_then(|d| d.get("claude")) // the driver's own config table
        .and_then(toml::Value::as_table)
}

/// Finds the bridge from configuration's other tables and the process
/// environment.
pub fn locate(other: &Table) -> ClaudeBridge {
    let t = table(other);
    let node = t
        .and_then(|t| t.get("node"))
        .and_then(toml::Value::as_str)
        .unwrap_or("node")
        .to_owned();
    let configured = t
        .and_then(|t| t.get("bridge"))
        .and_then(toml::Value::as_str)
        .map(|s| crate::paths::expand_home(Path::new(s)));
    let env = std::env::var_os(BRIDGE_ENV)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let (main, source) = pick(configured, env, exe_dir.as_deref());
    ClaudeBridge {
        found: main.is_file(),
        node,
        main,
        source,
    }
}

fn pick(
    configured: Option<PathBuf>,
    env: Option<PathBuf>,
    exe_dir: Option<&Path>,
) -> (PathBuf, &'static str) {
    if let Some(p) = configured {
        return (p, "config.toml [drivers.claude] bridge");
    }
    if let Some(p) = env {
        return (p, BRIDGE_ENV);
    }
    let mut candidates: Vec<(PathBuf, &'static str)> = Vec::new();
    if let Some(dir) = exe_dir {
        candidates.push((
            dir.join("../lib/agentcode/driver-claude/main.mjs"),
            "installed next to agentcode",
        ));
        candidates.push((
            dir.join("driver-claude/main.mjs"),
            "installed next to agentcode",
        ));
        for anc in dir.ancestors().skip(1) {
            candidates.push((anc.join(CHECKOUT_MAIN), "source checkout"));
        }
    }
    let built_from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    candidates.push((built_from.join(CHECKOUT_MAIN), "source checkout"));
    if let Some(hit) = candidates.iter().find(|(p, _)| p.is_file()) {
        return hit.clone();
    }
    // Nothing found: the checkout path, so `doctor` can say where to build.
    (built_from.join(CHECKOUT_MAIN), "not found")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configuration_wins_then_the_environment() {
        let (p, s) = pick(Some("/a.mjs".into()), Some("/b.mjs".into()), None);
        assert_eq!(
            (p.as_path(), s),
            (Path::new("/a.mjs"), "config.toml [drivers.claude] bridge")
        );
        let (p, s) = pick(None, Some("/b.mjs".into()), None);
        assert_eq!((p.as_path(), s), (Path::new("/b.mjs"), BRIDGE_ENV));
    }

    #[test]
    fn finds_a_checkout_above_the_program() {
        let dir = tempfile::tempdir().unwrap();
        let main = dir.path().join(CHECKOUT_MAIN);
        std::fs::create_dir_all(main.parent().unwrap()).unwrap();
        std::fs::write(&main, "").unwrap();
        let bin = dir.path().join("target/debug");
        std::fs::create_dir_all(&bin).unwrap();
        let (p, s) = pick(None, None, Some(&bin));
        assert_eq!(p, main);
        assert_eq!(s, "source checkout");
    }

    #[test]
    fn reads_the_table() {
        let t: Table =
            toml::from_str("[drivers.claude]\nnode = \"/opt/node\"\nbridge = \"/x/main.mjs\"\n")
                .unwrap();
        let b = locate(&t);
        assert_eq!(b.node, "/opt/node");
        assert_eq!(b.main, Path::new("/x/main.mjs"));
        assert!(!b.found);
    }
}
