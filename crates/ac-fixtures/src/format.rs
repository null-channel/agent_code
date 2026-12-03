//! The transcript format: line-delimited JSON, one record per line, the
//! first a [`Header`]. See `fixtures/README.md` for the full description.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::canon;

/// The transcript format version written in every header.
pub const FORMAT_VERSION: u32 = 1;

/// One line of a transcript, tagged by `type`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Record {
    /// The first line: what the transcript shows.
    Header(Header),
    /// One JSON-RPC message, in either direction.
    Message(MessageRecord),
    /// A named point in one client's stream: a disconnect, the server
    /// closing the connection, or a checkpoint with an expected view.
    Mark(Mark),
}

/// The first record of a transcript.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Header {
    /// [`FORMAT_VERSION`].
    pub format: u32,
    /// The scenario name, also the file name without `.jsonl`.
    pub scenario: String,
    /// One line about what the scenario shows.
    pub description: String,
    /// The main mock script (`script: <name>` in a prompt), or `none`.
    pub script: String,
    /// Every mock script the scenario's turns use, in order of first use.
    pub scripts: Vec<String>,
    /// The clients taking part, in order of first appearance.
    pub clients: Vec<ClientLabel>,
}

/// One client of a scenario.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClientLabel {
    /// The label used in records (`a`, `b`, ...).
    pub label: String,
    /// The `client.name` it sends in `initialize`.
    pub name: String,
    /// The `client.kind` it sends in `initialize`.
    pub kind: String,
}

/// Which way a message went.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    /// Sent by the client.
    ToServer,
    /// Received by the client.
    ToClient,
}

/// One JSON-RPC message.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MessageRecord {
    /// Which way it went.
    pub dir: Direction,
    /// The client's label.
    pub client: String,
    /// The client's connection number, from 1; a reconnect opens the next.
    pub conn: u32,
    /// Virtual milliseconds since the scenario started (the recorder runs
    /// on a paused clock), for pacing a replay.
    pub t: u64,
    /// The JSON-RPC message exactly as sent, after normalisation.
    pub message: Value,
}

/// What a mark means.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarkKind {
    /// The client dropped its connection here. Its next records belong to
    /// a new connection (`conn` + 1), which starts with `initialize`.
    Disconnect,
    /// The server closed the connection here.
    Closed,
    /// A point with an expected view in the view file.
    Checkpoint,
}

/// A named point in one client's stream.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Mark {
    /// What it means.
    pub kind: MarkKind,
    /// Its name, unique within the transcript (`disconnect`,
    /// `after_replay`, ...).
    pub name: String,
    /// The client's label.
    pub client: String,
    /// The client's connection number at that point.
    pub conn: u32,
    /// Virtual milliseconds since the scenario started.
    pub t: u64,
}

/// Why a transcript did not parse.
#[derive(Debug, thiserror::Error)]
pub enum FormatError {
    /// A line is not a record.
    #[error("line {line}: {message}")]
    Line {
        /// 1-based line number.
        line: usize,
        /// What went wrong.
        message: String,
    },
    /// The first line is not a header, or the format version is unknown.
    #[error("bad header: {0}")]
    Header(String),
}

/// A parsed transcript.
#[derive(Debug, Clone, PartialEq)]
pub struct Transcript {
    /// The header.
    pub header: Header,
    /// Every record after the header, in order.
    pub records: Vec<Record>,
}

impl Transcript {
    /// Parses line-delimited JSON. Empty lines are ignored.
    pub fn parse(text: &str) -> Result<Self, FormatError> {
        let mut header = None;
        let mut records = Vec::new();
        for (i, line) in text.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let rec: Record = serde_json::from_str(line).map_err(|e| FormatError::Line {
                line: i + 1,
                message: e.to_string(),
            })?;
            match (rec, header.is_none()) {
                (Record::Header(h), true) => header = Some(h),
                (_, true) => {
                    return Err(FormatError::Header(
                        "the first record is not a header".into(),
                    ));
                }
                (Record::Header(_), false) => {
                    return Err(FormatError::Line {
                        line: i + 1,
                        message: "a second header".into(),
                    });
                }
                (r, false) => records.push(r),
            }
        }
        let header = header.ok_or_else(|| FormatError::Header("the file is empty".into()))?;
        if header.format != FORMAT_VERSION {
            return Err(FormatError::Header(format!(
                "format {} is not {FORMAT_VERSION}",
                header.format
            )));
        }
        Ok(Self { header, records })
    }

    /// Writes the transcript as line-delimited canonical JSON (sorted keys).
    pub fn to_jsonl(&self) -> String {
        let mut out = String::new();
        let header = Record::Header(self.header.clone());
        for rec in std::iter::once(&header).chain(self.records.iter()) {
            // Records are plain data and always serialise.
            let v = serde_json::to_value(rec).unwrap_or(Value::Null);
            out.push_str(&canon::compact(&v));
            out.push('\n');
        }
        out
    }

    /// The message records, with their index in [`Transcript::records`].
    pub fn messages(&self) -> impl Iterator<Item = (usize, &MessageRecord)> {
        self.records
            .iter()
            .enumerate()
            .filter_map(|(i, r)| match r {
                Record::Message(m) => Some((i, m)),
                _ => None,
            })
    }

    /// The labels of the clients, in header order.
    pub fn client_labels(&self) -> Vec<String> {
        self.header
            .clients
            .iter()
            .map(|c| c.label.clone())
            .collect()
    }
}
