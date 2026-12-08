//! Test support: the real `agentcode` binary in temporary config, data and
//! runtime directories, with the mock driver, a PATH holding only what the
//! tests allow (no real agent can be found), and every process it starts
//! stopped when the test ends.
#![allow(clippy::unwrap_used, clippy::expect_used, dead_code)]

pub mod two;

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Output, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use serde_json::{Value, json};

/// The binary under test.
pub const BIN: &str = env!("CARGO_BIN_EXE_agentcode");

/// How long anything may take before a test gives up.
pub const WAIT: Duration = Duration::from_secs(30);

/// A stand-in `ssh`: drops options and the host, then runs the rest of its
/// command line here.
const FAKE_SSH: &str = "#!/bin/sh\n\
while [ $# -gt 0 ]; do\n\
  case \"$1\" in\n\
    --) shift; shift; break ;;\n\
    -*) shift ;;\n\
    *) shift; break ;;\n\
  esac\n\
done\n\
exec \"$@\"\n";

/// git without the user's or the system's configuration, with an
/// identity, never asking.
const GIT_ENV: &[(&str, &str)] = &[
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ("GIT_CONFIG_NOSYSTEM", "1"),
    ("GIT_TERMINAL_PROMPT", "0"),
    ("GIT_AUTHOR_NAME", "Test"),
    ("GIT_AUTHOR_EMAIL", "test@example.invalid"),
    ("GIT_COMMITTER_NAME", "Test"),
    ("GIT_COMMITTER_EMAIL", "test@example.invalid"),
];

fn git_env(c: &mut Command) {
    c.envs(GIT_ENV.iter().copied());
}

/// One isolated installation.
pub struct Env {
    _tmp: tempfile::TempDir,
    pub root: PathBuf,
    pub home: PathBuf,
    pub config: PathBuf,
    pub data: PathBuf,
    pub runtime: PathBuf,
    pub bin: PathBuf,
    pub project: PathBuf,
    children: Vec<Child>,
}

fn which(program: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join(program))
        .find(|p| p.is_file())
}

impl Env {
    pub fn new() -> Self {
        let tmp = tempfile::Builder::new().prefix("ac").tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let mk = |p: &str| {
            let d = root.join(p);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700)).unwrap();
            d
        };
        let home = mk("home");
        let config = mk("config");
        let data = mk("data");
        let runtime = mk("run");
        let bin = mk("bin");
        let project = mk("project");
        mk("config/agentcode");
        std::fs::write(
            config.join("agentcode/config.toml"),
            "[server]\ntelemetry_endpoint = \"\"\n",
        )
        .unwrap();
        std::os::unix::fs::symlink(BIN, bin.join("agentcode")).unwrap();
        if let Some(git) = which("git") {
            std::os::unix::fs::symlink(git, bin.join("git")).unwrap();
        }
        let ssh = bin.join("ssh");
        std::fs::write(&ssh, FAKE_SSH).unwrap();
        std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
        Self {
            _tmp: tmp,
            root,
            home,
            config,
            data,
            runtime,
            bin,
            project,
            children: Vec::new(),
        }
    }

    /// The socket the server listens on.
    pub fn socket(&self) -> PathBuf {
        self.runtime.join("agentcode/agentcode.sock")
    }

    /// A command for the binary with this installation's environment only.
    pub fn cmd<I, S>(&self, args: I) -> Command
    where
        I: IntoIterator<Item = S>,
        S: AsRef<std::ffi::OsStr>,
    {
        let mut c = Command::new(BIN);
        c.args(args)
            .env_clear()
            .env("HOME", &self.home)
            .env("PATH", &self.bin)
            .env("XDG_CONFIG_HOME", &self.config)
            .env("XDG_DATA_HOME", &self.data)
            .env("XDG_RUNTIME_DIR", &self.runtime)
            .env("AGENTCODE_MOCK_DRIVER", "1")
            .env(
                "AGENTCODE_CLAUDE_BRIDGE",
                self.root.join("no-such-bridge.mjs"),
            )
            .current_dir(&self.project)
            .stdin(Stdio::null());
        git_env(&mut c);
        c
    }

    /// Runs `git` in `dir` with this installation's environment; panics
    /// when it fails. Returns its stdout, trimmed.
    pub fn git(&self, dir: &Path, args: &[&str]) -> String {
        let mut c = Command::new(self.bin.join("git"));
        c.args(args)
            .env_clear()
            .env("HOME", &self.home)
            .env("PATH", &self.bin)
            .env("XDG_CONFIG_HOME", &self.config)
            .current_dir(dir)
            .stdin(Stdio::null());
        git_env(&mut c);
        let o = c.output().unwrap();
        assert!(
            o.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).trim().to_owned()
    }

    /// Writes an executable script into the installation's root.
    pub fn script(&self, name: &str, body: &str) -> PathBuf {
        let p = self.root.join(name);
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    /// Appends to the server's configuration file.
    pub fn configure(&self, text: &str) {
        let p = self.config.join("agentcode/config.toml");
        let mut s = std::fs::read_to_string(&p).unwrap();
        s.push_str(text);
        std::fs::write(p, s).unwrap();
    }

    /// This installation's environment as `VAR='value'` words, for a
    /// script that runs a command in it (a stand-in `ssh` that reaches
    /// this installation's server).
    pub fn env_words(&self) -> String {
        let mut words = vec![
            format!("HOME='{}'", s(&self.home)),
            format!("PATH='{}'", s(&self.bin)),
            format!("XDG_CONFIG_HOME='{}'", s(&self.config)),
            format!("XDG_DATA_HOME='{}'", s(&self.data)),
            format!("XDG_RUNTIME_DIR='{}'", s(&self.runtime)),
            "AGENTCODE_MOCK_DRIVER=1".to_owned(),
        ];
        words.extend(GIT_ENV.iter().map(|(k, v)| format!("{k}='{v}'")));
        words.join(" ")
    }

    /// Runs a command to completion.
    pub fn run<I, S>(&self, args: I) -> Output
    where
        I: IntoIterator<Item = S>,
        S: AsRef<std::ffi::OsStr>,
    {
        self.cmd(args).output().unwrap()
    }

    /// Starts `serve` with extra arguments and waits for its socket.
    pub fn serve(&mut self, extra: &[&str]) -> usize {
        let dir = self.project.clone();
        self.serve_from(&dir, extra)
    }

    /// [`Env::serve`] with the server's working directory `dir`.
    pub fn serve_from(&mut self, dir: &Path, extra: &[&str]) -> usize {
        self.serve_with(dir, extra, &[])
    }

    /// [`Env::serve`] with extra environment variables for the server.
    pub fn serve_env(&mut self, extra: &[&str], envs: &[(&str, &str)]) -> usize {
        let dir = self.project.clone();
        self.serve_with(&dir, extra, envs)
    }

    fn serve_with(&mut self, dir: &Path, extra: &[&str], envs: &[(&str, &str)]) -> usize {
        let log =
            std::fs::File::create(self.root.join(format!("serve-{}.log", self.children.len())))
                .unwrap();
        let mut args = vec!["serve", "--no-probe"];
        args.extend_from_slice(extra);
        let child = self
            .cmd(&args)
            .envs(envs.iter().copied())
            .current_dir(dir)
            .stdout(Stdio::from(log.try_clone().unwrap()))
            .stderr(Stdio::from(log))
            .spawn()
            .unwrap();
        self.children.push(child);
        let deadline = Instant::now() + WAIT;
        while std::os::unix::net::UnixStream::connect(self.socket()).is_err() {
            assert!(Instant::now() < deadline, "the server did not start");
            std::thread::sleep(Duration::from_millis(20));
        }
        self.children.len() - 1
    }

    /// Stops a server started with [`Env::serve`] with SIGTERM and returns
    /// its exit status.
    pub fn stop(&mut self, index: usize) -> std::process::ExitStatus {
        let child = &mut self.children[index];
        kill(Pid::from_raw(child.id() as i32), Signal::SIGTERM).unwrap();
        wait_child(child).expect("the server did not stop on SIGTERM")
    }

    /// Waits for a server started with [`Env::serve`] that something else
    /// stopped, and returns its exit status.
    pub fn exited(&mut self, index: usize) -> std::process::ExitStatus {
        wait_child(&mut self.children[index]).expect("the server did not exit")
    }

    /// The process id of a server started with [`Env::serve`].
    pub fn child_pid(&self, index: usize) -> i32 {
        self.children[index].id() as i32
    }

    /// True when something accepts connections on the socket.
    pub fn accepting(&self) -> bool {
        std::os::unix::net::UnixStream::connect(self.socket()).is_ok()
    }

    /// Starts the bridge.
    pub fn bridge(&mut self, extra: &[&str]) -> Bridge {
        let mut args = vec!["connect", "--stdio"];
        args.extend_from_slice(extra);
        let log = std::fs::File::create(
            self.root
                .join(format!("bridge-{}.log", self.children.len())),
        )
        .unwrap();
        let mut child = self
            .cmd(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::from(log))
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                let v: Value = serde_json::from_str(&line)
                    .unwrap_or_else(|e| panic!("bridge wrote a non-JSON line {line:?}: {e}"));
                if tx.send(v).is_err() {
                    break;
                }
            }
        });
        self.children.push(child);
        Bridge {
            stdin,
            rx,
            next_id: 1,
            seen: Vec::new(),
        }
    }

    /// The pid of the server a bridge started, from its pid file.
    pub fn server_pid(&self) -> Option<i32> {
        let p = self.runtime.join("agentcode/agentcode.sock.pid");
        std::fs::read_to_string(p).ok()?.trim().parse().ok()
    }
}

fn wait_child(child: &mut Child) -> Option<std::process::ExitStatus> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok(Some(s)) = child.try_wait() {
            return Some(s);
        }
        if Instant::now() > deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn alive(pid: i32) -> bool {
    kill(Pid::from_raw(pid), None).is_ok()
}

/// Stops a process that is not our child: SIGTERM, then SIGKILL.
pub fn stop_pid(pid: i32) {
    let _ = kill(Pid::from_raw(pid), Signal::SIGTERM);
    let deadline = Instant::now() + Duration::from_secs(10);
    while alive(pid) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    if alive(pid) {
        let _ = kill(Pid::from_raw(pid), Signal::SIGKILL);
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        for c in &mut self.children {
            if c.try_wait().ok().flatten().is_none() {
                let _ = kill(Pid::from_raw(c.id() as i32), Signal::SIGTERM);
                if wait_child(c).is_none() {
                    let _ = c.kill();
                    let _ = c.wait();
                }
            }
        }
        // A server a bridge started in the background.
        if let Some(pid) = self.server_pid() {
            stop_pid(pid);
        }
    }
}

/// The editor's end of a bridge.
pub struct Bridge {
    stdin: ChildStdin,
    rx: mpsc::Receiver<Value>,
    next_id: i64,
    /// Every message read so far, in order.
    pub seen: Vec<Value>,
}

impl Bridge {
    pub fn send(&mut self, v: &Value) {
        let mut line = serde_json::to_string(v).unwrap();
        line.push('\n');
        self.stdin.write_all(line.as_bytes()).unwrap();
        self.stdin.flush().unwrap();
    }

    /// The next message that matches, keeping everything read.
    pub fn until(&mut self, what: &str, pred: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + WAIT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let v = self
                .rx
                .recv_timeout(left)
                .unwrap_or_else(|_| panic!("timed out waiting for {what}; saw {:#?}", self.seen));
            self.seen.push(v.clone());
            if pred(&v) {
                return v;
            }
        }
    }

    /// Sends a request and waits for its response.
    pub fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        self.until(&format!("the answer to {method}"), |v| {
            v.get("id") == Some(&json!(id)) && v.get("method").is_none()
        })
    }

    /// Sends a request and returns its result, failing on an error.
    pub fn call(&mut self, method: &str, params: Value) -> Value {
        let r = self.request(method, params);
        assert!(r.get("error").is_none(), "{method} failed: {r}");
        r["result"].clone()
    }

    /// The next `bridge/status` with this state.
    pub fn status(&mut self, state: &str) -> Value {
        self.until(&format!("bridge/status {state}"), |v| {
            v["method"] == "bridge/status" && v["params"]["state"] == state
        })
    }

    /// The next session event of this type.
    pub fn event(&mut self, ty: &str) -> Value {
        self.until(&format!("event {ty}"), |v| {
            v["method"] == "event" && v["params"]["type"] == ty
        })
    }

    /// Closes the bridge's stdin.
    pub fn close(self) {
        drop(self.stdin);
    }
}

/// The `initialize` params an editor sends.
pub fn init_params() -> Value {
    json!({"protocol": 1, "client": {"name": "test-editor", "version": "0", "kind": "editor"}})
}

/// stdout as text.
pub fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

/// stderr as text.
pub fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

/// Asserts success and returns stdout.
pub fn ok(o: &Output) -> String {
    assert!(
        o.status.success(),
        "status {:?}\nstdout:\n{}\nstderr:\n{}",
        o.status,
        stdout(o),
        stderr(o)
    );
    stdout(o)
}

/// Parses stdout as JSON after asserting success.
pub fn ok_json(o: &Output) -> Value {
    let s = ok(o);
    serde_json::from_str(&s).unwrap_or_else(|e| panic!("not JSON ({e}): {s}"))
}

/// Path as a string.
pub fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}
