//! What the native driver keeps in its state directory.
//!
//! ```text
//! <state>/sessions/<session id>.jsonl    model-facing history of one session
//! <state>/projects/<project key>/rules.json   rules saved from "always allow"
//! ```
//!
//! A session's history is a list of *generations*. Each generation is an
//! append-only list of messages; compaction starts a new generation from a
//! summary plus the recent messages instead of editing the old one. Each
//! turn records where it started (generation and offset), which is what
//! rewind and fork cut at.
//!
//! On disk a session is a log of [`Entry`] records, one JSON object a line,
//! appended as the session changes (see `journal`). [`SessionRecord::apply`]
//! is the one place an entry changes a record, both live and on replay.
//! Rules files are written whole, to a temporary file renamed into place.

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
    /// Ids of turns removed by rewind (forking at one is invalid state).
    #[serde(default)]
    pub rewound: Vec<String>,
}

/// One change to a session record: a line of its log.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum Entry {
    /// The whole record. The first line of every log.
    Snapshot { record: SessionRecord },
    /// A message appended to the current generation.
    Message { message: Message },
    /// A new generation (compaction): a fresh history built from a summary.
    Generation { messages: Vec<Message> },
    /// A turn starts here.
    Turn { id: String },
    /// The turn and every later one were removed.
    Rewind { turn: String },
    /// The session configuration changed.
    Config { config: SessionConfig },
}

impl SessionRecord {
    pub fn new(id: String, config: SessionConfig) -> Self {
        Self {
            version: RECORD_VERSION,
            id,
            config,
            generations: vec![Vec::new()],
            turns: Vec::new(),
            rewound: Vec::new(),
        }
    }

    /// Applies one change.
    pub fn apply(&mut self, entry: &Entry) {
        match entry {
            Entry::Snapshot { record } => *self = record.clone(),
            Entry::Message { message } => self.append(message.clone()),
            Entry::Generation { messages } => self.replace_history(messages.clone()),
            Entry::Turn { id } => self.start_turn(id),
            Entry::Rewind { turn } => {
                if let Some(idx) = self.position(turn) {
                    self.rewind_to(idx);
                }
            }
            Entry::Config { config } => self.config = config.clone(),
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

    /// The message that started the latest turn (it may sit in an earlier
    /// generation when the turn was compacted).
    pub fn turn_prompt(&self) -> Option<&Message> {
        let mark = self.turns.last()?;
        self.generations.get(mark.generation)?.get(mark.offset)
    }

    pub fn position(&self, turn_id: &str) -> Option<usize> {
        self.turns.iter().position(|t| t.id == turn_id)
    }

    /// Removes turn `idx` and everything after it.
    pub fn rewind_to(&mut self, idx: usize) {
        let Some(mark) = self.turns.get(idx).cloned() else {
            return;
        };
        self.rewound
            .extend(self.turns[idx..].iter().map(|t| t.id.clone()));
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
pub(crate) async fn write_atomic(path: &Path, content: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        tokio::fs::create_dir_all(dir).await?;
    }
    let tmp = path.with_extension(format!("tmp-{}", uuid::Uuid::new_v4().simple()));
    tokio::fs::write(&tmp, content).await?;
    tokio::fs::rename(&tmp, path).await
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
}

impl RuleStore {
    pub fn open(state_dir: &Path, root: &Path) -> Self {
        let path = state_dir
            .join("projects")
            .join(project_key(root))
            .join("rules.json");
        Self { path }
    }

    // Other workers can save or revoke approvals during this session.
    // Atomic replacement lets readers see a complete snapshot without locking.
    pub async fn rules(&self) -> Vec<Rule> {
        match tokio::fs::read(&self.path).await {
            Ok(bytes) => match serde_json::from_slice::<RulesFile>(&bytes) {
                Ok(file) => file.rules,
                Err(e) => {
                    tracing::warn!(path = %self.path.display(), "ignoring unreadable saved rules: {e}");
                    Vec::new()
                }
            },
            Err(_) => Vec::new(),
        }
    }

    /// Serialize the whole read/merge/replace across worker processes. Lock
    /// a stable sibling because the rules file itself is renamed on save.
    pub async fn add(&self, rule: Rule) -> std::io::Result<()> {
        let path = self.path.clone();
        tokio::task::spawn_blocking(move || {
            use std::fs;
            use std::io::{Error, ErrorKind};
            if let Some(dir) = path.parent() {
                fs::create_dir_all(dir)?;
            }
            let lock = fs::File::options()
                .create(true)
                .append(true)
                .open(path.with_extension("lock"))?;
            lock.lock()?;
            let mut file: RulesFile = match fs::read(&path) {
                Ok(bytes) => serde_json::from_slice(&bytes)
                    .map_err(|e| Error::new(ErrorKind::InvalidData, e))?,
                Err(e) if e.kind() == ErrorKind::NotFound => RulesFile::default(),
                Err(e) => return Err(e),
            };
            if file.rules.contains(&rule) {
                return Ok(());
            }
            file.rules.push(rule);
            let text = serde_json::to_vec_pretty(&file).map_err(Error::other)?;
            let tmp = path.with_extension(format!("tmp-{}", uuid::Uuid::new_v4().simple()));
            fs::write(&tmp, text)?;
            fs::rename(tmp, path)
        })
        .await
        .map_err(std::io::Error::other)?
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
    fn entries_replay_to_the_same_record_and_remember_rewound_turns() {
        let entries = [
            Entry::Turn { id: "t1".into() },
            Entry::Message {
                message: Message::user_text("one"),
            },
            Entry::Turn { id: "t2".into() },
            Entry::Message {
                message: Message::user_text("two"),
            },
            Entry::Generation {
                messages: vec![Message::user_text("summary")],
            },
            Entry::Rewind { turn: "t2".into() },
        ];
        let mut r = SessionRecord::new("s".into(), SessionConfig::default());
        for e in &entries {
            r.apply(e);
        }
        assert_eq!(r.turns.len(), 1);
        assert_eq!(r.generations.len(), 1);
        assert_eq!(r.history(), &[Message::user_text("one")]);
        assert_eq!(r.rewound, ["t2"]);
        assert_eq!(r.turn_prompt(), Some(&Message::user_text("one")));
        // An unknown turn changes nothing.
        let before = r.clone();
        r.apply(&Entry::Rewind { turn: "x".into() });
        assert_eq!(r, before);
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
    async fn concurrent_workers_merge_saved_approvals() {
        use crate::rules::{Effect, RuleAction};
        let dir = tempfile::tempdir().unwrap();
        let first = RuleStore::open(dir.path(), dir.path());
        let second = RuleStore::open(dir.path(), dir.path());
        let a = Rule::exact(RuleAction::Execute, "ls", Effect::Allow);
        let b = Rule::exact(RuleAction::Execute, "pwd", Effect::Allow);
        let (one, two) = tokio::join!(first.add(a.clone()), second.add(b.clone()));
        one.unwrap();
        two.unwrap();
        let saved = first.rules().await;
        assert!(saved.contains(&a) && saved.contains(&b));
        assert_eq!(saved, second.rules().await);
    }

    #[tokio::test]
    async fn saved_rules_persist() {
        let dir = tempfile::tempdir().unwrap();
        let root = Path::new("/some/project");
        let s = RuleStore::open(dir.path(), root);
        let rule = Rule::exact(
            crate::rules::RuleAction::Execute,
            "ls",
            crate::rules::Effect::Allow,
        );
        s.add(rule.clone()).await.unwrap();
        let again = RuleStore::open(dir.path(), root);
        assert_eq!(again.rules().await, vec![rule]);
        let other = RuleStore::open(dir.path(), Path::new("/other/project"));
        assert!(other.rules().await.is_empty());
    }
}
