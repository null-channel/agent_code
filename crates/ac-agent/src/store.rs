//! What the native driver keeps in its state directory.
//!
//! ```text
//! <state>/sessions/<session id>.json     model-facing history of one session
//! <state>/projects/<project key>/rules.json   rules saved from "always allow"
//! ```
//!
//! A session's history is a list of *generations*. Each generation is an
//! append-only list of messages; compaction starts a new generation from a
//! summary plus the recent turns instead of editing the old one. Each turn
//! records where it started (generation and offset), which is what rewind
//! and fork cut at. Files are written whole, to a temporary file renamed
//! into place.

use std::path::{Path, PathBuf};

use ac_llm::Message;
use ac_protocol::driver::ResumeToken;
use ac_protocol::model::SessionConfig;
use serde::{Deserialize, Serialize};

use crate::rules::Rule;

/// The record format version.
const RECORD_VERSION: u32 = 1;

/// Where one turn started.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct TurnMark {
    pub id: String,
    pub generation: usize,
    pub offset: usize,
}

/// One session's persisted state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct SessionRecord {
    pub version: u32,
    pub id: String,
    pub config: SessionConfig,
    pub generations: Vec<Vec<Message>>,
    pub turns: Vec<TurnMark>,
}

impl SessionRecord {
    pub fn new(id: String, config: SessionConfig) -> Self {
        Self {
            version: RECORD_VERSION,
            id,
            config,
            generations: vec![Vec::new()],
            turns: Vec::new(),
        }
    }

    /// The current history.
    pub fn history(&self) -> &[Message] {
        self.generations.last().map(Vec::as_slice).unwrap_or(&[])
    }

    pub fn append(&mut self, m: Message) {
        if self.generations.is_empty() {
            self.generations.push(Vec::new());
        }
        if let Some(g) = self.generations.last_mut() {
            g.push(m);
        }
    }

    /// Starts a new generation (compaction).
    pub fn replace_history(&mut self, messages: Vec<Message>) {
        self.generations.push(messages);
    }

    /// Records a new turn starting now.
    pub fn start_turn(&mut self, id: &str) {
        let generation = self.generations.len().saturating_sub(1);
        let offset = self.history().len();
        self.turns.push(TurnMark {
            id: id.to_owned(),
            generation,
            offset,
        });
    }

    pub fn position(&self, turn_id: &str) -> Option<usize> {
        self.turns.iter().position(|t| t.id == turn_id)
    }

    /// Removes turn `idx` and everything after it.
    pub fn rewind_to(&mut self, idx: usize) {
        let Some(mark) = self.turns.get(idx).cloned() else {
            return;
        };
        self.generations.truncate(mark.generation + 1);
        if let Some(g) = self.generations.get_mut(mark.generation) {
            g.truncate(mark.offset);
        }
        self.turns.truncate(idx);
    }

    /// A copy holding turn `idx` and everything before it, under a new id.
    pub fn fork_through(&self, idx: usize, new_id: String) -> Self {
        let mut out = self.clone();
        out.id = new_id;
        if let Some(next) = self.turns.get(idx + 1).cloned() {
            out.generations.truncate(next.generation + 1);
            if let Some(g) = out.generations.get_mut(next.generation) {
                g.truncate(next.offset);
            }
        }
        out.turns.truncate(idx + 1);
        out
    }
}

/// The resume token's content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct TokenData {
    pub native: u32,
    pub session: String,
}

impl TokenData {
    pub fn token(session: &str) -> ResumeToken {
        let data = Self {
            native: 1,
            session: session.to_owned(),
        };
        ResumeToken(serde_json::to_string(&data).unwrap_or_default())
    }

    pub fn parse(token: &ResumeToken) -> Option<Self> {
        let d: Self = serde_json::from_str(&token.0).ok()?;
        let safe = !d.session.is_empty()
            && d.session
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        (d.native == 1 && safe).then_some(d)
    }
}

/// Writes `content` to `path` through a temporary file.
async fn write_atomic(path: &Path, content: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        tokio::fs::create_dir_all(dir).await?;
    }
    let tmp = path.with_extension(format!("tmp-{}", uuid::Uuid::new_v4().simple()));
    tokio::fs::write(&tmp, content).await?;
    tokio::fs::rename(&tmp, path).await
}

/// Session records under `<state>/sessions`.
#[derive(Debug, Clone)]
pub(crate) struct SessionStore {
    dir: PathBuf,
}

impl SessionStore {
    pub fn new(state_dir: &Path) -> Self {
        Self {
            dir: state_dir.join("sessions"),
        }
    }

    fn path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.json"))
    }

    pub async fn load(&self, id: &str) -> std::io::Result<Option<SessionRecord>> {
        match tokio::fs::read_to_string(self.path(id)).await {
            Ok(text) => serde_json::from_str(&text)
                .map(Some)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub async fn save(&self, record: &SessionRecord) -> std::io::Result<()> {
        let text = serde_json::to_string(record)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        write_atomic(&self.path(&record.id), &text).await
    }
}

/// A short stable key for a project directory: its name made safe plus a
/// 64-bit FNV-1a hash of the full path.
pub(crate) fn project_key(root: &Path) -> String {
    let full = root.to_string_lossy();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in full.bytes() {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    let name: String = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .take(32)
        .collect();
    format!("{name}-{hash:016x}")
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct RulesFile {
    #[serde(default)]
    rules: Vec<Rule>,
}

/// Rules saved from "always allow" answers for one project.
#[derive(Debug)]
pub(crate) struct RuleStore {
    path: PathBuf,
    rules: tokio::sync::Mutex<Vec<Rule>>,
}

impl RuleStore {
    /// Loads the project's saved rules (none when the file is missing or
    /// unreadable; a broken file is logged and replaced on the next save).
    pub async fn open(state_dir: &Path, root: &Path) -> Self {
        let path = state_dir
            .join("projects")
            .join(project_key(root))
            .join("rules.json");
        let rules = match tokio::fs::read_to_string(&path).await {
            Ok(text) => match serde_json::from_str::<RulesFile>(&text) {
                Ok(f) => f.rules,
                Err(e) => {
                    tracing::warn!(path = %path.display(), "ignoring unreadable saved rules: {e}");
                    Vec::new()
                }
            },
            Err(_) => Vec::new(),
        };
        Self {
            path,
            rules: tokio::sync::Mutex::new(rules),
        }
    }

    pub async fn rules(&self) -> Vec<Rule> {
        self.rules.lock().await.clone()
    }

    /// Adds a rule and writes the file.
    pub async fn add(&self, rule: Rule) -> std::io::Result<()> {
        let mut rules = self.rules.lock().await;
        if !rules.contains(&rule) {
            rules.push(rule);
        }
        let file = RulesFile {
            rules: rules.clone(),
        };
        let text = serde_json::to_string_pretty(&file)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        write_atomic(&self.path, &text).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record() -> SessionRecord {
        let mut r = SessionRecord::new("s".into(), SessionConfig::default());
        r.start_turn("t1");
        r.append(Message::user_text("one"));
        r.append(Message::user_text("one reply"));
        r.start_turn("t2");
        r.append(Message::user_text("two"));
        r.replace_history(vec![
            Message::user_text("summary"),
            Message::user_text("two"),
        ]);
        r.append(Message::user_text("two reply"));
        r.start_turn("t3");
        r.append(Message::user_text("three"));
        r
    }

    #[test]
    fn rewind_goes_back_to_the_turn_start_across_compaction() {
        let mut r = record();
        r.rewind_to(1);
        assert_eq!(r.generations.len(), 1);
        assert_eq!(r.history().len(), 2);
        assert_eq!(r.turns.len(), 1);
    }

    #[test]
    fn fork_keeps_the_turn_and_its_compacted_tail() {
        let r = record();
        let f = r.fork_through(1, "f".into());
        assert_eq!(f.turns.len(), 2);
        assert_eq!(f.history().len(), 3);
        let f = r.fork_through(0, "f".into());
        assert_eq!(f.history().len(), 2);
        let f = r.fork_through(2, "f".into());
        assert_eq!(f.history(), r.history());
    }

    #[test]
    fn tokens_round_trip_and_reject_paths() {
        let t = TokenData::token("abc-1");
        assert_eq!(TokenData::parse(&t).unwrap().session, "abc-1");
        let bad = ResumeToken(r#"{"native":1,"session":"../x"}"#.into());
        assert!(TokenData::parse(&bad).is_none());
    }

    #[tokio::test]
    async fn saved_rules_persist() {
        let dir = tempfile::tempdir().unwrap();
        let root = Path::new("/some/project");
        let s = RuleStore::open(dir.path(), root).await;
        let rule = Rule::exact(
            crate::rules::RuleAction::Execute,
            "ls",
            crate::rules::Effect::Allow,
        );
        s.add(rule.clone()).await.unwrap();
        let again = RuleStore::open(dir.path(), root).await;
        assert_eq!(again.rules().await, vec![rule]);
        let other = RuleStore::open(dir.path(), Path::new("/other/project")).await;
        assert!(other.rules().await.is_empty());
    }
}
