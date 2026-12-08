//! Two computers: a near installation whose server reaches a far one
//! through a stand-in `ssh` (`AGENTCODE_SSH`) that ignores the host and
//! runs `agentcode connect --stdio` in the far installation's environment,
//! and a bare repository both clone from. No real `ssh` runs.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::{Env, WAIT, ok, ok_json, s};

/// The near and far installations, both serving.
pub struct Two {
    pub near: Env,
    pub far: Env,
    /// The far server's index in `far`, to stop it.
    pub far_server: usize,
    /// A bare repository: the `origin` of the near project.
    pub hub: PathBuf,
}

impl Two {
    /// Both servers running; the far one not yet added.
    pub fn new() -> Self {
        Self::configured(|_| String::new())
    }

    /// [`Two::new`], with `near_config(near)` appended to the near server's
    /// configuration before it starts.
    pub fn configured(near_config: impl FnOnce(&Env) -> String) -> Self {
        let mut far = Env::new();
        let far_server = far.serve(&[]);
        let mut near = Env::new();
        near.configure(&near_config(&near));
        // The far computer is reached by any host but `nowhere`, which
        // fails as an unknown host does.
        let ssh = near.script(
            "fake-ssh",
            &format!(
                "case \"$*\" in *' nowhere '*) echo 'ssh: Could not resolve hostname nowhere' >&2; exit 255 ;; esac\n\
                 export {}\n\
                 exec agentcode --no-start connect --stdio",
                far.env_words()
            ),
        );
        near.serve_env(&[], &[("AGENTCODE_SSH", &s(&ssh))]);
        let hub = near.root.join("hub.git");
        near.git(
            &near.root,
            &["init", "-q", "--bare", "-b", "main", "hub.git"],
        );
        Self {
            near,
            far,
            far_server,
            hub,
        }
    }

    /// Makes the near project a git repository with one commit, pushed to
    /// the hub as its `origin`.
    pub fn publish_near_project(&self) {
        let p = &self.near.project;
        self.near.git(p, &["init", "-q", "-b", "main"]);
        std::fs::write(p.join("README.md"), "hello\n").unwrap();
        self.near.git(p, &["add", "-A"]);
        self.near.git(p, &["commit", "-q", "-m", "first"]);
        self.near
            .git(p, &["remote", "add", "origin", &s(&self.hub)]);
        self.near.git(p, &["push", "-q", "-u", "origin", "main"]);
    }

    /// Adds the far computer as `far` and waits until it is connected.
    pub fn add_far(&self) -> Value {
        let out = ok(&self
            .near
            .run(["machines", "add", "far-host", "--name", "far"]));
        assert!(out.contains("far is connected"), "{out}");
        self.machine("far").unwrap()
    }

    /// A computer from `machines --json`, by name.
    pub fn machine(&self, name: &str) -> Option<Value> {
        let list = ok_json(&self.near.run(["--json", "machines"]));
        list.as_array()?.iter().find(|m| m["name"] == name).cloned()
    }

    /// Waits until the computer `name` has this status.
    pub fn wait_status(&self, name: &str, status: &str) -> Value {
        let deadline = Instant::now() + WAIT;
        loop {
            if let Some(m) = self.machine(name)
                && m["status"] == status
            {
                return m;
            }
            assert!(Instant::now() < deadline, "{name} never became {status}");
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// The hub's commit on `branch`, if it has the branch.
    pub fn hub_head(&self, branch: &str) -> Option<String> {
        let out = std::process::Command::new(self.near.bin.join("git"))
            .args(["--git-dir", &s(&self.hub), "rev-parse", "--verify", "-q"])
            .arg(format!("refs/heads/{branch}"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("HOME", &self.near.home)
            .output()
            .unwrap();
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
    }
}
