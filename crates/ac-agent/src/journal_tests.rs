use ac_llm::Message;
use ac_protocol::model::SessionConfig;

use super::*;

fn line(e: &Entry) -> String {
    format!("{}\n", serde_json::to_string(e).unwrap())
}

fn fresh(id: &str) -> SessionRecord {
    SessionRecord::new(id.into(), SessionConfig::default())
}

#[tokio::test]
async fn appends_one_line_per_change_and_replays_them() {
    let dir = tempfile::tempdir().unwrap();
    let store = SessionStore::new(dir.path());
    let (mut record, mut log) = store.open("s1", Some(fresh("s1"))).await.unwrap();
    let path = dir.path().join("sessions/s1.jsonl");
    let entries = [
        Entry::Turn { id: "t1".into() },
        Entry::Message {
            message: Message::user_text("one"),
        },
        Entry::Generation {
            messages: vec![Message::user_text("summary")],
        },
        Entry::Message {
            message: Message::user_text("two"),
        },
    ];
    let mut sizes = Vec::new();
    for e in &entries {
        record.apply(e);
        log.append(std::slice::from_ref(e)).await.unwrap();
        sizes.push(std::fs::metadata(&path).unwrap().len());
    }
    // Each append adds only its own line: the file is never rewritten.
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(text.lines().count(), 5);
    assert!(text.starts_with(r#"{"kind":"snapshot""#));
    assert_eq!(
        sizes[3] - sizes[2],
        line(&entries[3]).len() as u64,
        "one message, one line"
    );
    drop(log);
    let (again, _log) = store.open("s1", None).await.unwrap();
    assert_eq!(again, record);
    assert_eq!(again.generations.len(), 2);
    assert_eq!(
        again.history(),
        &[Message::user_text("summary"), Message::user_text("two")]
    );
}

#[tokio::test]
async fn a_cut_off_last_line_is_dropped_and_appending_goes_on() {
    let dir = tempfile::tempdir().unwrap();
    let store = SessionStore::new(dir.path());
    let (mut record, mut log) = store.open("s2", Some(fresh("s2"))).await.unwrap();
    let e = Entry::Message {
        message: Message::user_text("kept"),
    };
    record.apply(&e);
    log.append(std::slice::from_ref(&e)).await.unwrap();
    drop(log);
    // A crash in the middle of the next write.
    let path = dir.path().join("sessions/s2.jsonl");
    let partial = line(&Entry::Message {
        message: Message::user_text("lost"),
    });
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap();
    f.write_all(&partial.as_bytes()[..partial.len() / 2])
        .unwrap();
    drop(f);

    let (mut again, mut log) = store.open("s2", None).await.unwrap();
    assert_eq!(again, record);
    let e = Entry::Message {
        message: Message::user_text("after"),
    };
    again.apply(&e);
    log.append(std::slice::from_ref(&e)).await.unwrap();
    drop(log);
    let (third, _log) = store.open("s2", None).await.unwrap();
    assert_eq!(third, again);
    assert_eq!(third.history().len(), 2);
}

#[tokio::test]
async fn a_last_line_missing_only_its_newline_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sessions/s3.jsonl");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let rec = fresh("s3");
    let mut text = line(&Entry::Snapshot {
        record: rec.clone(),
    });
    let tail = line(&Entry::Message {
        message: Message::user_text("x"),
    });
    text.push_str(tail.trim_end());
    std::fs::write(&path, text).unwrap();
    let store = SessionStore::new(dir.path());
    let (r, mut log) = store.open("s3", None).await.unwrap();
    assert_eq!(r.history().len(), 1);
    log.append(&[Entry::Message {
        message: Message::user_text("y"),
    }])
    .await
    .unwrap();
    drop(log);
    let (r, _log) = store.open("s3", None).await.unwrap();
    assert_eq!(r.history().len(), 2);
}

#[test]
fn a_bad_line_in_the_middle_is_an_error() {
    let mut text = line(&Entry::Snapshot { record: fresh("s") });
    text.push_str("{not json\n");
    text.push_str(&line(&Entry::Turn { id: "t".into() }));
    assert!(replay(text.as_bytes()).is_err());
    let no_snapshot = line(&Entry::Turn { id: "t".into() });
    assert!(replay(no_snapshot.as_bytes()).is_err());
    assert_eq!(replay(b"").unwrap().0, None);
}

#[tokio::test]
async fn a_second_open_is_refused_while_the_first_is_live() {
    let dir = tempfile::tempdir().unwrap();
    let store = SessionStore::new(dir.path());
    let (_r, log) = store.open("s4", Some(fresh("s4"))).await.unwrap();
    let err = store.open("s4", None).await.unwrap_err();
    assert!(matches!(err, OpenError::Busy(_)), "{err:?}");
    drop(log);
    store.open("s4", None).await.unwrap();
}

#[tokio::test]
async fn missing_sessions_are_not_found_and_leave_nothing_behind() {
    let dir = tempfile::tempdir().unwrap();
    let store = SessionStore::new(dir.path());
    let err = store.open("nope", None).await.unwrap_err();
    assert!(matches!(err, OpenError::NotFound(_)), "{err:?}");
    assert!(!dir.path().join("sessions/nope.jsonl").exists());
}

#[tokio::test]
async fn reads_a_session_saved_whole_by_an_earlier_version() {
    let dir = tempfile::tempdir().unwrap();
    let mut rec = fresh("old");
    rec.start_turn("t1");
    rec.append(Message::user_text("hello"));
    let legacy = serde_json::to_string(&rec).unwrap();
    std::fs::create_dir_all(dir.path().join("sessions")).unwrap();
    std::fs::write(dir.path().join("sessions/old.json"), legacy).unwrap();
    let store = SessionStore::new(dir.path());
    let (r, _log) = store.open("old", None).await.unwrap();
    assert_eq!(r, rec);
    assert!(dir.path().join("sessions/old.jsonl").exists());
}

#[tokio::test]
async fn create_writes_a_snapshot_once() {
    let dir = tempfile::tempdir().unwrap();
    let store = SessionStore::new(dir.path());
    let rec = fresh("f");
    store.create(&rec).await.unwrap();
    assert!(store.create(&rec).await.is_err());
    let (r, _log) = store.open("f", None).await.unwrap();
    assert_eq!(r, rec);
}
