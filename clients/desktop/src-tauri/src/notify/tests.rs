use super::*;

#[test]
fn notification_text_is_clipped_and_not_markup() {
    assert_eq!(clip("short", 10), "short");
    assert_eq!(clip("abcdef", 3), "abc…");
    assert_eq!(
        escape_markup("<b>x</b> & y"),
        "&lt;b&gt;x&lt;/b&gt; &amp; y"
    );
}

#[test]
fn the_indicator_counts_waiting_sessions() {
    assert_eq!(attention_text(0), "agentcode");
    assert_eq!(attention_text(1), "agentcode: 1 session is waiting for you");
    assert_eq!(
        attention_text(3),
        "agentcode: 3 sessions are waiting for you"
    );
}

#[test]
fn notes_parse_from_the_web_view() {
    let note: Note = serde_json::from_value(serde_json::json!({
        "title": "Waiting for you",
        "body": "Fix the build",
        "serverId": "local",
        "sessionId": "ses_1"
    }))
    .unwrap();
    assert_eq!(note.session_id, "ses_1");
    assert_eq!(note.server_id, "local");
}
