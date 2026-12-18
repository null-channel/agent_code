//! Optional, read-only detail for a child whose parent only received
//! activity markers. Local rollouts are version-dependent. Fail closed on
//! unknown shapes and never return raw records, inherited context, tool
//! arguments, reasoning or encrypted message bodies.

use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};

use ac_protocol::Timestamp;
use ac_protocol::driver::ResumeToken;
use ac_protocol::model::{Item, ItemBody, ToolKind};
use serde_json::{Map, Value, json};

use crate::config::Settings;
use crate::token::SessionToken;

/// Read the messages of the invocation named by a server-held item. No
/// caller-supplied path or thread id is accepted from a client.
pub fn read(token: &ResumeToken, settings: &Map<String, Value>, item: &Item) -> Option<Value> {
    let parent = SessionToken::decode(token).ok()?.codex_thread;
    let ItemBody::ToolCall(call) = &item.body else {
        return None;
    };
    let input = call.input.as_ref()?;
    let (child, path) = match call.tool.kind {
        ToolKind::Subagent => (input["thread"].as_str()?, input["agent"].as_str()?),
        ToolKind::Other if input["type"] == "subAgentActivity" => (
            input["agentThreadId"].as_str()?,
            input["agentPath"].as_str()?,
        ),
        _ => return None,
    };
    let env = Settings::from_map(settings).launch.env;
    let home = env
        .get("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("CODEX_HOME").map(PathBuf::from))
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".codex")))?;
    if !home.is_absolute() {
        return None;
    }
    let file = rollout(&home.join("sessions"), child, item.created_at)?;
    // Bound the work per user-initiated request, including an actively
    // growing rollout. Skip inherited lines without deserializing them.
    let lines = BufReader::new(file.take(32 * 1024 * 1024)).split(b'\n');
    details(lines, &parent, child, path, item.created_at.unix_millis())
}

fn rollout(root: &Path, id: &str, created: Timestamp) -> Option<File> {
    if id.len() != 36 || !id.bytes().all(|c| c.is_ascii_hexdigit() || c == b'-') {
        return None;
    }
    let root = root.canonicalize().ok()?;
    let suffix = format!("-{id}.jsonl");
    // Rollout directories use local dates, whereas items are dated in UTC.
    let date = created.datetime().date();
    for day in [Some(date), date.previous_day(), date.next_day()]
        .into_iter()
        .flatten()
    {
        let dir = root.join(format!(
            "{:04}/{:02}/{:02}",
            day.year(),
            u8::from(day.month()),
            day.day()
        ));
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.take(8192).flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if name.starts_with("rollout-")
                && name.ends_with(&suffix)
                && entry.file_type().ok()?.is_file()
            {
                let path = entry.path().canonicalize().ok()?;
                if path.starts_with(&root) {
                    return File::open(path).ok();
                }
            }
        }
    }
    None
}

fn details(
    mut lines: impl Iterator<Item = std::io::Result<Vec<u8>>>,
    parent: &str,
    child: &str,
    path: &str,
    started: i64,
) -> Option<Value> {
    let first: Value = serde_json::from_slice(&lines.next()?.ok()?).ok()?;
    let meta = &first["payload"];
    let spawn = &meta["source"]["subagent"]["thread_spawn"];
    if first["type"] != "session_meta"
        || meta["id"] != child
        || spawn["parent_thread_id"] != parent
        || spawn["agent_path"] != path
    {
        return None;
    }
    let boundary = usize::try_from(meta["subagent_history_start_ordinal"].as_u64()?).ok()?;
    let mut info = json!({
        "nickname":spawn["agent_nickname"].as_str(),
        "role":spawn["agent_role"].as_str(),
    });
    let mut turn = None;
    let mut updates = Vec::new();
    for line in lines.skip(boundary.checked_sub(1)?) {
        let line = line.ok()?;
        let Ok(event) = serde_json::from_slice::<Value>(&line) else {
            break;
        };
        let p = &event["payload"];
        let kind = event["type"].as_str();
        if kind == Some("event_msg") && p["type"] == "task_started" {
            if turn.is_some() {
                break;
            }
            let ms = p["started_at"].as_i64()?.checked_mul(1000)?;
            if started.abs_diff(ms) <= 5000 {
                turn = Some(p["turn_id"].as_str()?.to_owned());
            }
            continue;
        }
        let Some(id) = turn.as_deref() else { continue };
        if kind == Some("response_item") && p["type"] == "agent_message" && p["recipient"] == path {
            assignment(p, &mut info);
        }
        if p["turn_id"] != id {
            continue;
        }
        if kind == Some("turn_context") {
            info["model"] = json!(p["model"].as_str());
            info["reasoningEffort"] = json!(p["effort"].as_str());
        }
        if kind != Some("event_msg") {
            continue;
        }
        if p["type"] == "task_complete" {
            break;
        }
        let item = &p["item"];
        if p["thread_id"] != child
            || p["type"] != "item_completed"
            || item["type"] != "AgentMessage"
        {
            continue;
        }
        let Some(parts) = item["content"].as_array() else {
            continue;
        };
        let text = parts
            .iter()
            .filter(|c| c["type"] == "Text")
            .filter_map(|c| c["text"].as_str())
            .collect::<String>();
        if text.is_empty() {
            continue;
        }
        match item["phase"].as_str() {
            Some("commentary") if updates.len() < 12 => updates.push(bounded(&text, 4096)),
            Some("final_answer") => info["result"] = json!(bounded(&text, 65536)),
            _ => {}
        }
    }
    turn?;
    info["updates"] = json!(updates);
    Some(info)
}

fn bounded(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_owned();
    }
    format!("{}…", &text[..text.floor_char_boundary(limit)])
}

fn assignment(message: &Value, info: &mut Value) {
    let Some(parts) = message["content"].as_array() else {
        return;
    };
    let Some(header) = parts.first().and_then(|v| v["text"].as_str()) else {
        return;
    };
    if !header.starts_with("Message Type: NEW_TASK\n") {
        return;
    }
    if parts.iter().any(|c| c["type"] == "encrypted_content") {
        info["promptEncrypted"] = json!(true);
        return;
    }
    let text = parts
        .iter()
        .filter(|c| c["type"] == "input_text")
        .filter_map(|c| c["text"].as_str())
        .collect::<String>();
    if let Some((_, prompt)) = text.split_once("\nPayload:\n")
        && !prompt.is_empty()
    {
        info["prompt"] = json!(bounded(prompt, 65536));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_reads_this_child_and_invocation_after_the_fork() {
        let lines = [
            json!({"type":"session_meta","payload":{"id":"c","subagent_history_start_ordinal":3,"source":{"subagent":{"thread_spawn":{"parent_thread_id":"p","agent_path":"/root/client","agent_nickname":"Scout"}}}}}),
            json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"old","started_at":50}}),
            json!({"type":"event_msg","payload":{"type":"task_complete","turn_id":"old"}}),
            json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"u","started_at":50}}),
            json!({"type":"turn_context","payload":{"turn_id":"u","model":"small","effort":"high"}}),
            json!({"type":"response_item","payload":{"type":"agent_message","recipient":"/root/client","content":[{"type":"input_text","text":"Message Type: NEW_TASK\nPayload:\n"},{"type":"encrypted_content","text":"private"}]}}),
            json!({"type":"event_msg","payload":{"thread_id":"c","type":"item_completed","turn_id":"u","item":{"type":"AgentMessage","phase":"commentary","content":[{"type":"Text","text":"Checking tests"}]}}}),
            json!({"type":"event_msg","payload":{"thread_id":"c","type":"item_completed","turn_id":"u","item":{"type":"AgentMessage","phase":"final_answer","content":[{"type":"Text","text":"Passed"}]}}}),
            json!({"type":"event_msg","payload":{"type":"task_complete","turn_id":"u"}}),
        ];
        let records = || lines.iter().map(|v| Ok(v.to_string().into_bytes()));
        let read = |p, c, path, ms| details(records(), p, c, path, ms);
        assert_eq!(
            read("p", "c", "/root/client", 50300),
            Some(json!({
                "nickname":"Scout","role":null,"model":"small","reasoningEffort":"high",
                "promptEncrypted":true,"updates":["Checking tests"],"result":"Passed"
            }))
        );
        assert_eq!(read("other", "c", "/root/client", 50300), None);
        assert_eq!(read("p", "other", "/root/client", 50300), None);
        assert_eq!(read("p", "c", "/root/editor", 50300), None);
        assert_eq!(read("p", "c", "/root/client", 65000), None);
    }

    #[test]
    fn separates_plain_assignment_from_followup_messages() {
        let mut info = json!({});
        for kind in ["NEW_TASK", "MESSAGE"] {
            assignment(
                &json!({"content":[{"type":"input_text","text":format!("Message Type: {kind}\nPayload:\n")},{"type":"input_text","text":format!("do {kind}")}]}),
                &mut info,
            );
        }
        assert_eq!(info, json!({"prompt":"do NEW_TASK"}));
    }
}
