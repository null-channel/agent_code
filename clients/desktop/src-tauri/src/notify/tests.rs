use super::pending::{MAX_PENDING, Pending};
use super::*;

fn open(session: &str) -> OpenSession {
    OpenSession {
        server_id: "local".into(),
        session_id: session.into(),
    }
}

#[test]
fn clicks_find_their_session_once() {
    let mut p = Pending::default();
    p.insert(7, open("ses_1"));
    p.insert(8, open("ses_2"));
    assert_eq!(p.take(8), Some(open("ses_2")));
    assert_eq!(p.take(8), None);
    p.forget(7);
    assert!(p.is_empty());
}

#[test]
fn a_day_of_notifications_stays_bounded() {
    let mut p = Pending::default();
    for id in 1..=10_000u32 {
        p.insert(id, open(&format!("ses_{id}")));
    }
    assert_eq!(p.len(), MAX_PENDING);
    // The oldest are forgotten; the newest still open their session.
    assert_eq!(p.take(1), None);
    assert_eq!(p.take(10_000), Some(open("ses_10000")));
}

#[test]
fn a_new_note_for_a_session_replaces_the_shown_one() {
    let mut p = Pending::default();
    assert_eq!(p.replaces(&open("ses_1")), 0);
    p.insert(3, open("ses_1"));
    p.insert(4, open("ses_2"));
    assert_eq!(p.replaces(&open("ses_1")), 3);
    // The server reuses the id it replaces.
    p.insert(3, open("ses_1"));
    assert_eq!(p.len(), 2);
}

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
