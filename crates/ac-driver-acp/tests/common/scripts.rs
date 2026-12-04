//! What the fake agent does for each prompt. The prompt's first text block
//! picks the script; anything unknown is a plain answer.

use std::sync::Arc;

use agent_client_protocol::v1::schema as acp;
use serde_json::{Value, json};

use super::fake::Agent;

fn chunk(text: &str) -> Value {
    json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}})
}

/// Runs a script; returns the stop reason, or `None` to die.
pub async fn run(a: &Arc<Agent>, text: &str) -> Option<&'static str> {
    let word = text.split_whitespace().next().unwrap_or("");
    match word {
        "long" => {
            a.update(chunk("working"));
            a.until_cancelled().await;
            Some("cancelled")
        }
        "stubborn" => {
            a.update(chunk("ignoring cancel"));
            tokio::time::sleep(std::time::Duration::from_secs(60)).await;
            Some("end_turn")
        }
        "permission" => Some(permission(a).await),
        "question" => Some(question(a).await),
        "files" => Some(files(a, text).await),
        "die" => {
            a.update(chunk("about to fail"));
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            None
        }
        "unknown" => Some(unknown(a).await),
        "deaf" => {
            a.stop_reading();
            a.update(chunk("no longer listening"));
            Some("end_turn")
        }
        "permission_die" => {
            a.update(
                json!({"sessionUpdate": "tool_call", "toolCallId": "t1", "title": "Run ls",
                "kind": "execute", "status": "pending"}),
            );
            let agent = a.clone();
            tokio::spawn(async move {
                agent
                    .call(
                        "session/request_permission",
                        json!({"sessionId": "s1", "toolCall": {"toolCallId": "t1"},
                        "options": [{"optionId": "yes", "name": "Allow", "kind": "allow_once"}]}),
                    )
                    .await
            });
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            None
        }
        "rich" => Some(rich(a).await),
        // `title <words>`: names the session `<words>` (empty when none),
        // then answers.
        "title" => {
            let title = text.trim_start().strip_prefix("title").unwrap_or("").trim();
            a.update(
                json!({"sessionUpdate": "session_info_update", "title": title,
                "updatedAt": "2026-12-04T00:00:00Z"}),
            );
            a.update(chunk("named"));
            Some("end_turn")
        }
        // Clears the title (`null`), then answers.
        "untitle" => {
            a.update(json!({"sessionUpdate": "session_info_update", "title": null}));
            a.update(chunk("unnamed"));
            Some("end_turn")
        }
        "usage" => {
            a.update(
                json!({"sessionUpdate": "usage_update", "used": 1000, "size": 200000,
                "cost": {"amount": 0.25, "currency": "USD"}}),
            );
            a.update(chunk("done"));
            a.update(
                json!({"sessionUpdate": "usage_update", "used": 1500, "size": 200000,
                "cost": {"amount": 0.5, "currency": "USD"}}),
            );
            Some("end_turn")
        }
        _ => {
            a.update(
                json!({"sessionUpdate": "agent_message_chunk", "messageId": "m1",
                "content": {"type": "text", "text": "Hello"}}),
            );
            a.update(
                json!({"sessionUpdate": "agent_message_chunk", "messageId": "m1",
                "content": {"type": "text", "text": " world"}}),
            );
            Some("end_turn")
        }
    }
}

async fn permission(a: &Arc<Agent>) -> &'static str {
    a.update(
        json!({"sessionUpdate": "tool_call", "toolCallId": "t1", "title": "Run ls",
        "kind": "execute", "status": "pending", "rawInput": {"command": "ls"}}),
    );
    let resp = a
        .call(
            "session/request_permission",
            json!({"sessionId": "s1",
            "toolCall": {"toolCallId": "t1"},
            "options": [
                {"optionId": "yes", "name": "Allow", "kind": "allow_once"},
                {"optionId": "always", "name": "Always", "kind": "allow_always"},
                {"optionId": "no", "name": "Deny", "kind": "reject_once"}
            ]}),
        )
        .await;
    let Some(r) = a.check::<acp::RequestPermissionResponse>("permission response", &resp) else {
        return "end_turn";
    };
    match r.outcome {
        acp::RequestPermissionOutcome::Selected(s) if s.option_id.to_string() != "no" => {
            a.update(json!({"sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "completed",
                "content": [{"type": "content", "content": {"type": "text", "text": "a.txt"}}]}));
            a.update(chunk(&format!("allowed:{}", s.option_id)));
            "end_turn"
        }
        acp::RequestPermissionOutcome::Selected(_) => {
            a.update(json!({"sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "failed"}));
            a.update(chunk("denied"));
            "end_turn"
        }
        _ => "cancelled",
    }
}

async fn question(a: &Arc<Agent>) -> &'static str {
    let resp = a
        .call(
            "elicitation/create",
            json!({"sessionId": "s1", "mode": "form", "message": "Pick a branch",
                "requestedSchema": {"type": "object", "properties": {
                    "branch": {"type": "string", "title": "Branch", "enum": ["main", "dev"]},
                    "note": {"type": "string", "description": "Anything else?"}
                }, "required": ["branch"]}}),
        )
        .await;
    let Some(r) = a.check::<acp::CreateElicitationResponse>("elicitation response", &resp) else {
        return "end_turn";
    };
    let said = match r.action {
        acp::ElicitationAction::Accept(acc) => format!(
            "accepted:{}",
            serde_json::to_string(&acc.content).unwrap_or_default()
        ),
        acp::ElicitationAction::Decline => "declined".into(),
        acp::ElicitationAction::Cancel => return "cancelled",
        _ => "other".into(),
    };
    a.update(chunk(&said));
    "end_turn"
}

/// `files <dir>`: writes and reads a file and runs a command in a terminal
/// shown in a tool call.
async fn files(a: &Arc<Agent>, text: &str) -> &'static str {
    let dir = text.split_whitespace().nth(1).unwrap_or(".");
    let path = format!("{dir}/notes/a.txt");
    let w = a
        .call(
            "fs/write_text_file",
            json!({"sessionId": "s1", "path": path, "content": "one\ntwo\nthree\n"}),
        )
        .await;
    a.check::<acp::WriteTextFileResponse>("write response", &w);
    let r = a
        .call(
            "fs/read_text_file",
            json!({"sessionId": "s1", "path": path, "line": 2, "limit": 1}),
        )
        .await;
    let read = a
        .check::<acp::ReadTextFileResponse>("read response", &r)
        .map(|r| r.content)
        .unwrap_or_default();
    let missing = a
        .call(
            "fs/read_text_file",
            json!({"sessionId": "s1", "path": format!("{dir}/nope.txt")}),
        )
        .await;
    let outside = a
        .call(
            "fs/read_text_file",
            json!({"sessionId": "s1", "path": "/etc/passwd"}),
        )
        .await;
    let created = a
        .call("terminal/create", json!({"sessionId": "s1", "command": "sh",
            "args": ["-c", "echo out; sleep 0.2; echo more"], "env": [{"name": "X", "value": "1"}]}))
        .await;
    let Some(t) = a.check::<acp::CreateTerminalResponse>("terminal/create response", &created)
    else {
        return "end_turn";
    };
    let tid = t.terminal_id.to_string();
    a.update(json!({"sessionUpdate": "tool_call", "toolCallId": "t9", "title": "Run the script",
        "kind": "execute", "status": "in_progress", "content": [{"type": "terminal", "terminalId": tid}]}));
    let exit = a
        .call(
            "terminal/wait_for_exit",
            json!({"sessionId": "s1", "terminalId": tid}),
        )
        .await;
    a.check::<acp::WaitForTerminalExitResponse>("wait response", &exit);
    let out = a
        .call(
            "terminal/output",
            json!({"sessionId": "s1", "terminalId": tid}),
        )
        .await;
    let output = a
        .check::<acp::TerminalOutputResponse>("output response", &out)
        .map(|o| o.output)
        .unwrap_or_default();
    a.call(
        "terminal/release",
        json!({"sessionId": "s1", "terminalId": tid}),
    )
    .await;
    a.update(
        json!({"sessionUpdate": "tool_call_update", "toolCallId": "t9", "status": "completed"}),
    );
    let report = json!({
        "read": read,
        "missing": missing["error"]["code"],
        "outside": outside["error"]["code"],
        "exit": exit["exitCode"],
        "output": output,
    });
    a.update(chunk(&report.to_string()));
    "end_turn"
}

async fn unknown(a: &Arc<Agent>) -> &'static str {
    a.update(json!({"sessionUpdate": "brand_new_update", "stuff": 1}));
    a.update(json!({"sessionUpdate": "agent_message_chunk"}));
    a.send_raw(json!({"jsonrpc": "2.0", "method": "_vendor/ping", "params": {}}));
    a.send_raw(
        json!({"jsonrpc": "2.0", "method": "session/brand_new", "params": {"sessionId": "s1"}}),
    );
    let ext = a.call("_vendor/ask", json!({})).await;
    a.update(json!({"sessionUpdate": "tool_call", "toolCallId": "t5", "title": "Odd tool",
        "kind": "teleport", "status": "pending",
        "content": [{"type": "hologram"}, {"type": "content", "content": {"type": "text", "text": "kept"}}]}));
    a.update(
        json!({"sessionUpdate": "tool_call_update", "toolCallId": "t5", "status": "completed"}),
    );
    a.update(json!({"sessionUpdate": "session_info_update", "title": "A title"}));
    a.update(chunk(&format!("ext:{}", ext["error"]["code"])));
    "end_turn"
}

async fn rich(a: &Arc<Agent>) -> &'static str {
    a.update(json!({"sessionUpdate": "agent_thought_chunk", "content": {"type": "text", "text": "Thinking"}}));
    a.update(json!({"sessionUpdate": "plan", "entries": [
        {"content": "Read", "priority": "high", "status": "in_progress"},
        {"content": "Write", "priority": "low", "status": "pending"}]}));
    a.update(json!({"sessionUpdate": "tool_call", "toolCallId": "e1", "title": "Edit a.txt", "kind": "edit",
        "status": "in_progress", "locations": [{"path": "/w/a.txt", "line": 2}],
        "content": [{"type": "diff", "path": "/w/a.txt", "oldText": "one\ntwo\n", "newText": "one\n2\n"}]}));
    a.update(
        json!({"sessionUpdate": "tool_call_update", "toolCallId": "e1", "status": "completed"}),
    );
    a.update(json!({"sessionUpdate": "plan", "entries": [
        {"content": "Read", "priority": "high", "status": "completed"},
        {"content": "Write", "priority": "low", "status": "completed"}]}));
    a.update(
        json!({"sessionUpdate": "usage_update", "used": 10, "size": 100,
        "_meta": {"agentcode": {"usage": {"input": 40, "output": 12}}}}),
    );
    a.update(json!({"sessionUpdate": "current_mode_update", "currentModeId": "plan"}));
    a.update(chunk("Done"));
    "end_turn"
}
