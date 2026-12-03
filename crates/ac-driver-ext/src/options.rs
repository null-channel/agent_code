//! [`ExtDriverOptions`]: how the host runs driver processes, and
//! [`LaunchSpec`]: which program to run, read from an agent's settings.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use ac_protocol::DriverKind;
use ac_protocol::driver::{DriverError, HostInfo};
use ac_protocol::framing::MAX_MESSAGE_BYTES;
use serde_json::{Map, Value};

/// The driver kind the host registers under by default (`driver = "ext"`).
pub const EXT_KIND: &str = "ext";

/// The agent settings key naming the driver program: an array of strings
/// (program then arguments), or a single string (a program without
/// arguments). Never run through a shell.
pub const SETTINGS_COMMAND: &str = "command";

/// The agent settings key adding environment variables for the driver
/// process: an object of strings. The process gets the server's environment
/// plus these.
pub const SETTINGS_ENV: &str = "env";

/// How an [`crate::ExtDriver`] runs its driver processes.
#[derive(Debug, Clone)]
pub struct ExtDriverOptions {
    /// The kind reported in the descriptor. `ext` by default; a server that
    /// registers a bundled bridge under its own kind sets that kind here.
    pub kind: DriverKind,
    /// Display name in the descriptor.
    pub name: String,
    /// The command used when an agent's settings name none. `None` means
    /// settings must always name one.
    pub default_command: Option<Vec<String>>,
    /// Who the host is, sent in `driver/initialize`.
    pub host: HostInfo,
    /// How long `driver/initialize` may take after the process starts.
    pub initialize_timeout: Duration,
    /// How long `session/open` may take.
    pub open_timeout: Duration,
    /// How long `driver/probe` may take.
    pub probe_timeout: Duration,
    /// How long any other call may take. A driver that does not answer in
    /// time is treated as hung: it is killed and every session on it ends
    /// with `fatal`.
    pub request_timeout: Duration,
    /// After the answer to `driver/shutdown`, how long the process has to
    /// exit before it is killed.
    pub shutdown_grace: Duration,
    /// A process left without sessions is shut down after this long.
    /// `None` keeps it until the driver is shut down or dropped.
    pub idle_timeout: Option<Duration>,
    /// The longest line accepted from a driver's stdout, excluding the
    /// newline. A longer line is a protocol error that ends the process.
    pub max_line_bytes: usize,
}

impl Default for ExtDriverOptions {
    fn default() -> Self {
        Self {
            kind: DriverKind::from(EXT_KIND),
            name: "External driver".to_owned(),
            default_command: None,
            host: HostInfo {
                name: "agentcode".to_owned(),
                version: env!("CARGO_PKG_VERSION").to_owned(),
            },
            initialize_timeout: Duration::from_secs(30),
            open_timeout: Duration::from_secs(120),
            probe_timeout: Duration::from_secs(60),
            request_timeout: Duration::from_secs(30),
            shutdown_grace: Duration::from_secs(3),
            idle_timeout: Some(Duration::from_secs(60)),
            max_line_bytes: MAX_MESSAGE_BYTES,
        }
    }
}

/// Which program to run and what to add to its environment. Processes are
/// shared between sessions with equal specs.
///
/// `Debug` shows the program and the names of added variables, never their
/// values.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct LaunchSpec {
    /// The program.
    pub program: String,
    /// Its arguments.
    pub args: Vec<String>,
    /// Variables added to the server's environment.
    pub env: BTreeMap<String, String>,
    /// The directory the process starts in. Set by [`Self::for_dir`] when
    /// the program is a relative path; `None`: the server's own.
    pub cwd: Option<String>,
}

impl std::fmt::Debug for LaunchSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LaunchSpec")
            .field("program", &self.program)
            .field("args", &self.args.len())
            .field("env", &self.env.keys().collect::<Vec<_>>())
            .field("cwd", &self.cwd)
            .finish()
    }
}

impl LaunchSpec {
    /// Reads the spec from an agent's settings (`command`, `env`), falling
    /// back to `default_command`. Errors are `invalid_params`.
    pub fn from_settings(
        settings: &Map<String, Value>,
        default_command: Option<&[String]>,
    ) -> Result<Self, DriverError> {
        let command: Vec<String> = match settings.get(SETTINGS_COMMAND) {
            None | Some(Value::Null) => match default_command {
                Some(c) => c.to_vec(),
                None => return Err(invalid("agent settings name no `command` to run")),
            },
            Some(Value::String(s)) => vec![s.clone()],
            Some(Value::Array(items)) => items
                .iter()
                .map(|v| match v {
                    Value::String(s) => Ok(s.clone()),
                    _ => Err(invalid("`command` must be an array of strings")),
                })
                .collect::<Result<_, _>>()?,
            Some(_) => return Err(invalid("`command` must be an array of strings")),
        };
        let mut parts = command.into_iter();
        let program = match parts.next() {
            Some(p) if !p.trim().is_empty() => p,
            _ => return Err(invalid("`command` is empty")),
        };
        let env = match settings.get(SETTINGS_ENV) {
            None | Some(Value::Null) => BTreeMap::new(),
            Some(Value::Object(m)) => m
                .iter()
                .map(|(k, v)| match v {
                    Value::String(s) => Ok((k.clone(), s.clone())),
                    // Say which variable, never its value.
                    _ => Err(invalid(&format!("`env.{k}` must be a string"))),
                })
                .collect::<Result<_, _>>()?,
            Some(_) => return Err(invalid("`env` must be an object of strings")),
        };
        Ok(Self {
            program,
            args: parts.collect(),
            env,
            cwd: None,
        })
    }

    /// The spec for an agent whose relative paths mean paths in `cwd` (a
    /// session's working directory, or the directory a probe is given).
    /// The program is resolved explicitly, never against the server's own
    /// working directory:
    ///
    /// - an absolute path is kept;
    /// - a relative path (`./driver`, `bin/driver`) is joined to `cwd`, and
    ///   the process starts in `cwd`;
    /// - a bare name (`node`) is looked up on the absolute entries of the
    ///   `PATH` the process gets (from `env`, else the server's); the
    ///   process starts in the server's directory as before, so one process
    ///   still serves every directory.
    ///
    /// Errors: `not_installed` when a bare name is on no `PATH` entry;
    /// `invalid_params` when `cwd` is not absolute.
    pub fn for_dir(mut self, cwd: &str) -> Result<Self, DriverError> {
        if !Path::new(cwd).is_absolute() {
            // Relative to the server's own directory: never used.
            return Err(DriverError::InvalidParams {
                message: format!("the working directory `{cwd}` is not an absolute path"),
            });
        }
        let program = Path::new(&self.program);
        if program.is_absolute() {
            return Ok(self);
        }
        let path = crate::program::path_for(self.env.iter());
        let resolved = crate::program::resolve(&self.program, Path::new(cwd), path.as_deref())
            .map_err(|e| DriverError::NotInstalled {
                message: format!("could not start driver program `{}`: {e}", self.program),
            })?;
        if !crate::program::is_bare(&self.program) {
            self.cwd = Some(cwd.to_owned());
        }
        self.program = resolved.to_string_lossy().into_owned();
        Ok(self)
    }

    /// The spec when no directory is given (a probe without one): a bare
    /// name is resolved on `PATH` exactly as [`Self::for_dir`] resolves it,
    /// so the spec names the same process a session's does and a probe
    /// reuses it; any other program is kept as is (as before).
    ///
    /// Errors: `not_installed` when a bare name is on no `PATH` entry.
    pub fn on_path(self) -> Result<Self, DriverError> {
        if !crate::program::is_bare(&self.program) {
            return Ok(self);
        }
        // The directory is not used for a bare name.
        self.for_dir("/")
    }

    /// A short label for logs: the program's file name.
    pub fn label(&self) -> String {
        std::path::Path::new(&self.program)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.program.clone())
    }
}

fn invalid(message: &str) -> DriverError {
    DriverError::InvalidParams {
        message: message.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn settings(v: Value) -> Map<String, Value> {
        match v {
            Value::Object(m) => m,
            _ => Map::new(),
        }
    }

    #[test]
    fn reads_command_and_env() {
        let s = settings(json!({"command": ["node", "a.mjs", "--x"], "env": {"A": "1"}}));
        let spec = LaunchSpec::from_settings(&s, None).unwrap();
        assert_eq!(spec.program, "node");
        assert_eq!(spec.args, vec!["a.mjs", "--x"]);
        assert_eq!(spec.env.get("A").map(String::as_str), Some("1"));
        assert_eq!(spec.label(), "node");
    }

    #[test]
    fn a_string_command_is_a_program_without_arguments() {
        let s = settings(json!({"command": "/usr/bin/my-driver"}));
        let spec = LaunchSpec::from_settings(&s, None).unwrap();
        assert_eq!(spec.program, "/usr/bin/my-driver");
        assert!(spec.args.is_empty());
        assert_eq!(spec.label(), "my-driver");
    }

    #[test]
    fn falls_back_to_the_default_command() {
        let default = vec!["node".to_owned(), "bridge.mjs".to_owned()];
        let spec = LaunchSpec::from_settings(&Map::new(), Some(&default)).unwrap();
        assert_eq!(spec.args, vec!["bridge.mjs"]);
        let err = LaunchSpec::from_settings(&Map::new(), None).unwrap_err();
        assert!(matches!(err, DriverError::InvalidParams { .. }));
    }

    #[test]
    fn rejects_bad_shapes() {
        for bad in [
            json!({"command": []}),
            json!({"command": [""]}),
            json!({"command": [1]}),
            json!({"command": {"a": 1}}),
            json!({"command": ["x"], "env": {"A": 1}}),
            json!({"command": ["x"], "env": ["A"]}),
        ] {
            let r = LaunchSpec::from_settings(&settings(bad.clone()), None);
            assert!(matches!(r, Err(DriverError::InvalidParams { .. })), "{bad}");
        }
    }

    #[test]
    fn for_dir_resolves_the_program_for_the_directory() {
        let spec = |c: Value| LaunchSpec::from_settings(&settings(json!({"command": c})), None);
        let abs = spec(json!(["/usr/bin/x"])).unwrap();
        assert_eq!(abs.clone().for_dir("/p").unwrap(), abs);
        let rel = spec(json!(["./bin/x", "a"]))
            .unwrap()
            .for_dir("/p")
            .unwrap();
        assert_eq!(rel.program, "/p/./bin/x");
        assert_eq!(rel.cwd.as_deref(), Some("/p"));
        assert_eq!(rel.args, vec!["a"]);
        let rel = spec(json!(["bin/x"])).unwrap().for_dir("/p").unwrap();
        assert_eq!(rel.program, "/p/bin/x");
        // A bare name on no absolute PATH entry is not installed; a bare
        // name found keeps the server's directory.
        let missing = settings(json!({"command": ["agentcode-no-such-x"], "env": {"PATH": "."}}));
        let r = LaunchSpec::from_settings(&missing, None)
            .unwrap()
            .for_dir("/p");
        assert!(matches!(r, Err(DriverError::NotInstalled { .. })), "{r:?}");
        let sh = settings(json!({"command": ["sh"], "env": {"PATH": "/bin:/usr/bin"}}));
        let found = LaunchSpec::from_settings(&sh, None)
            .unwrap()
            .for_dir("/p")
            .unwrap();
        assert!(found.program.ends_with("/sh"), "{found:?}");
        assert!(Path::new(&found.program).is_absolute());
        assert_eq!(found.cwd, None);
        // A relative directory is refused, whatever the program.
        for c in [json!(["/usr/bin/x"]), json!(["./x"]), json!(["sh"])] {
            let r = spec(c).unwrap().for_dir("p");
            assert!(matches!(r, Err(DriverError::InvalidParams { .. })), "{r:?}");
        }
    }

    #[test]
    fn debug_never_shows_env_values() {
        let s = settings(json!({"command": ["x"], "env": {"SECRET_NAME": "hunter2"}}));
        let spec = LaunchSpec::from_settings(&s, None).unwrap();
        let shown = format!("{spec:?}");
        assert!(shown.contains("SECRET_NAME"));
        assert!(!shown.contains("hunter2"));
    }
}
