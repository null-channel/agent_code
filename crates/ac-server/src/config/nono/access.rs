//! Runtime additions to a project's supervisor policy. No secret values.
//! Session grants are daemon-local. Only explicit project grants reach disk.
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use ac_protocol::{ErrorObject, ProjectId, SessionId};
use serde::{Deserialize, Serialize};
use tokio::time::Instant;

use super::super::ConfigPaths;

/// Reserved by the daemon on every supported session open.
pub const SESSION: &str = "_agentcode_access_session";
pub const TEMPORARY: &str = "access.temporary";
pub const PROJECT: &str = "access.project";
pub const DENY: &str = "access.deny";

pub(crate) fn is_approval(resolution: &ac_protocol::model::Resolution) -> bool {
    matches!(resolution, ac_protocol::model::Resolution::Option(o)
        if matches!(o.option_id.as_str(), TEMPORARY | PROJECT))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    ReadFile,
    WriteFile,
    ReadDirectory,
    WriteDirectory,
    Domain,
    ConnectPort,
    Credential,
}

impl Kind {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::ReadFile => "Read file",
            Self::WriteFile => "Read and write file",
            Self::ReadDirectory => "Read directory recursively",
            Self::WriteDirectory => "Read and write directory recursively",
            Self::Domain => "Allow proxy access to all paths on host",
            Self::ConnectPort => "Allow outbound TCP to any host on port",
            Self::Credential => "Use proxy credential for all permitted operations",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Grant {
    pub kind: Kind,
    pub resource: String,
}

fn hostname(s: &str) -> bool {
    s.len() <= 253
        && s.contains('.')
        && s.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
        && s.rsplit('.')
            .next()
            .is_some_and(|label| label.bytes().any(|b| b.is_ascii_alphabetic()))
}

fn safe_text(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 1024
        && s.trim() == s
        && !s.chars().any(|c| {
            c.is_control()
                || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'\u{2028}'|'\u{2029}')
        })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Proposal {
    pub kind: Kind,
    pub resource: String,
    pub reason: String,
}

impl Proposal {
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let p: Self = serde_json::from_str(text).ok()?;
        safe_text(&p.reason).then_some(p)
    }
}

#[derive(Default)]
struct State {
    project: BTreeSet<Grant>,
    sessions: HashMap<SessionId, Vec<(Grant, Option<Instant>)>>,
}

/// A snapshot for one launch. Stop the worker by the first expiry.
#[derive(Default)]
pub struct Grants {
    pub resources: BTreeSet<Grant>,
    pub deadline: Option<Instant>,
}

pub struct Access {
    file: PathBuf,
    private: Vec<PathBuf>,
    state: Mutex<State>,
}

fn failed() -> ErrorObject {
    ErrorObject::internal("Could not save project access. Check the private nono-grants directory.")
}

impl Access {
    pub fn load(paths: &ConfigPaths, id: &ProjectId) -> Result<Self, String> {
        if !super::name(id.as_str()) {
            return Err("invalid project ID for sandbox access".into());
        }
        let file = paths
            .config_dir
            .join("nono-grants")
            .join(format!("{id}.json"));
        let bad = || {
            format!(
                "cannot load sandbox permissions for {id} from {}",
                file.display()
            )
        };
        let project = match std::fs::read(&file) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| bad())?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeSet::new(),
            Err(_) => return Err(bad()),
        };
        // The supervisor's profiles can contain secret sources and define
        // the policy for later launches. Never grant them to a worker.
        let mut private = vec![
            paths.config_dir.clone(),
            paths.data_dir.clone(),
            paths.config_dir.with_file_name("nono"),
            paths.data_dir.with_file_name("nono"),
        ];
        if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") {
            private.push(PathBuf::from(runtime).join("agentcode"));
        }
        private.extend(private.clone().iter().filter_map(|p| p.canonicalize().ok()));
        Ok(Self {
            file,
            private,
            state: Mutex::new(State {
                project,
                ..Default::default()
            }),
        })
    }

    // Validate again on every launch. A saved path must never silently
    // follow a replacement symlink or grow from one file to a directory.
    pub(crate) fn valid(&self, grant: &Grant) -> bool {
        let s = grant.resource.as_str();
        if !safe_text(s) {
            return false;
        }
        match grant.kind {
            Kind::Credential => super::name(s),
            Kind::Domain => hostname(s),
            Kind::ConnectPort => s.parse::<u16>().is_ok_and(|p| p != 0 && p.to_string() == s),
            kind => {
                let p = Path::new(s);
                let dir = matches!(kind, Kind::ReadDirectory | Kind::WriteDirectory);
                p.is_absolute()
                    && p.parent().is_some()
                    && !s.contains(['*', '?', '[', ']', '$', '~', ','])
                    && !self
                        .private
                        .iter()
                        .any(|d| p.starts_with(d) || d.starts_with(p))
                    && p.canonicalize()
                        .is_ok_and(|c| c.as_os_str() == p.as_os_str())
                    && if dir { p.is_dir() } else { p.is_file() }
            }
        }
    }

    pub fn snapshot(&self, sid: Option<&SessionId>) -> Grants {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let mut result = Grants {
            resources: state.project.clone(),
            deadline: None,
        };
        if let Some(items) = sid.and_then(|id| state.sessions.get_mut(id)) {
            let now = Instant::now();
            items.retain(|(_, until)| until.is_none_or(|t| t > now));
            for (grant, until) in items {
                if result.resources.insert(grant.clone())
                    && let Some(t) = *until
                {
                    result.deadline = Some(result.deadline.map_or(t, |old| old.min(t)));
                }
            }
        }
        drop(state);
        result.resources.retain(|grant| self.valid(grant));
        result
    }

    pub(crate) fn approve(
        &self,
        sid: SessionId,
        grant: Grant,
        scope: Lifetime,
    ) -> Result<(), ErrorObject> {
        if !self.valid(&grant) {
            return Err(ErrorObject::invalid_state(
                "The requested resource is invalid or has changed.",
            ));
        }
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        match scope {
            Lifetime::Temporary(duration) => {
                let items = state.sessions.entry(sid).or_default();
                items.retain(|(g, _)| *g != grant);
                items.push((grant, duration.map(|d| Instant::now() + d)));
            }
            Lifetime::Project => {
                let mut next = state.project.clone();
                if !next.insert(grant) {
                    return Ok(());
                }
                let dir = self.file.parent().ok_or_else(failed)?;
                std::fs::create_dir_all(dir).map_err(|_| failed())?;
                let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|_| failed())?;
                serde_json::to_writer_pretty(&mut tmp, &next).map_err(|_| failed())?;
                tmp.as_file().sync_all().map_err(|_| failed())?;
                tmp.persist(&self.file).map_err(|_| failed())?;
                state.project = next;
            }
        }
        Ok(())
    }

    pub(crate) fn forget(&self, sid: &SessionId) {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .sessions
            .remove(sid);
    }
}

#[derive(Debug, PartialEq)]
pub(crate) enum Lifetime {
    Temporary(Option<Duration>),
    Project,
}

impl Lifetime {
    // CONTRACT: option IDs select the scope, note carries the optional
    // whole-minute duration. Never promote an invalid duration to session.
    pub(crate) fn parse(id: &str, note: Option<&str>) -> Result<Self, ErrorObject> {
        let invalid = || {
            ErrorObject::invalid_param(
                "resolution",
                "Choose session access or a positive duration in minutes.",
            )
        };
        match (id, note) {
            (PROJECT, None) => Ok(Self::Project),
            (TEMPORARY, None) => Ok(Self::Temporary(None)),
            (TEMPORARY, Some(s)) => {
                let minutes = s
                    .strip_prefix("minutes=")
                    .and_then(|v| v.parse::<u32>().ok())
                    .filter(|n| *n > 0)
                    .ok_or_else(invalid)?;
                Ok(Self::Temporary(Some(Duration::from_secs(
                    u64::from(minutes) * 60,
                ))))
            }
            _ => Err(invalid()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn paths(root: &Path) -> ConfigPaths {
        ConfigPaths {
            config_dir: root.join("config"),
            data_dir: root.join("data"),
        }
    }

    #[tokio::test(start_paused = true)]
    async fn temporary_grants_are_session_bound_and_never_reach_disk() {
        let tmp = tempfile::tempdir().unwrap();
        let dirs = paths(tmp.path());
        let project = ProjectId::generate();
        let store = Access::load(&dirs, &project).unwrap();
        let id = SessionId::generate();
        let other = SessionId::generate();
        let timed = Grant {
            kind: Kind::Domain,
            resource: "docs.example.org".into(),
        };
        let session = Grant {
            kind: Kind::Credential,
            resource: "inventory".into(),
        };
        let saved = Grant {
            kind: Kind::ConnectPort,
            resource: "8080".into(),
        };
        store
            .approve(
                id.clone(),
                timed.clone(),
                Lifetime::parse(TEMPORARY, Some("minutes=5")).unwrap(),
            )
            .unwrap();
        store
            .approve(
                id.clone(),
                session.clone(),
                Lifetime::parse(TEMPORARY, None).unwrap(),
            )
            .unwrap();
        assert!(!store.file.exists());
        assert!(store.snapshot(Some(&other)).resources.is_empty());
        assert!(store.snapshot(None).resources.is_empty());
        store
            .approve(id.clone(), saved.clone(), Lifetime::Project)
            .unwrap();
        let grants = store.snapshot(Some(&id));
        assert_eq!(grants.resources.len(), 3);
        assert_eq!(
            grants.deadline,
            Some(Instant::now() + Duration::from_secs(300))
        );
        tokio::time::advance(Duration::from_secs(300)).await;
        let remaining = store.snapshot(Some(&id));
        assert!(!remaining.resources.contains(&timed));
        assert!(remaining.resources.contains(&session));
        assert!(remaining.deadline.is_none());
        store.forget(&id);
        assert_eq!(store.snapshot(Some(&id)).resources.len(), 1);
        let reloaded = Access::load(&dirs, &project).unwrap();
        assert_eq!(
            reloaded.snapshot(Some(&other)).resources,
            BTreeSet::from([saved])
        );
        assert!(
            Access::load(&dirs, &ProjectId::generate())
                .unwrap()
                .snapshot(None)
                .resources
                .is_empty()
        );
    }

    #[test]
    fn invalid_durations_and_ambiguous_targets_fail_closed() {
        for note in [
            "",
            "minutes=0",
            "minutes=-1",
            "minutes=1.5",
            "minutes=4294967296",
            "forever",
        ] {
            assert!(Lifetime::parse(TEMPORARY, Some(note)).is_err());
        }
        let tmp = tempfile::tempdir().unwrap();
        let dirs = paths(tmp.path());
        let store = Access::load(&dirs, &ProjectId::generate()).unwrap();
        for (kind, value) in [
            (Kind::ReadFile, "../key"),
            (Kind::ReadDirectory, "/"),
            (Kind::Credential, "--allow-net"),
            (Kind::Credential, "service\nname"),
            (Kind::Domain, "*.example.org"),
            (Kind::Domain, "https://example.org"),
            (Kind::ConnectPort, "0"),
            (Kind::ConnectPort, "65536"),
        ] {
            assert!(!store.valid(&Grant {
                kind,
                resource: value.into()
            }));
        }
        std::fs::create_dir_all(&dirs.config_dir).unwrap();
        let protected = Grant {
            kind: Kind::WriteDirectory,
            resource: dirs.config_dir.display().to_string(),
        };
        assert!(!store.valid(&protected));
        let profiles = dirs.config_dir.with_file_name("nono").join("profiles");
        std::fs::create_dir_all(&profiles).unwrap();
        assert!(!store.valid(&Grant {
            kind: Kind::WriteDirectory,
            resource: profiles.canonicalize().unwrap().display().to_string(),
        }));
        let path = tmp.path().canonicalize().unwrap().join("outside");
        std::fs::write(&path, "dummy").unwrap();
        let file = Grant {
            kind: Kind::ReadFile,
            resource: path.display().to_string(),
        };
        store
            .approve(SessionId::generate(), file, Lifetime::Project)
            .unwrap();
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert!(store.snapshot(None).resources.is_empty());
    }
}
