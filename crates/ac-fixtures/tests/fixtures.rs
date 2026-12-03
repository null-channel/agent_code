//! The committed fixtures: they validate against the schema, parse into the
//! protocol types, reproduce their views, play through the replayer, and
//! are what the generator produces (deterministically).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::{BufRead, BufReader, Cursor, Write};

use ac_fixtures::format::{Direction, Record, Transcript};
use ac_fixtures::schema::{Schema, check_transcript};
use ac_fixtures::{ReplayEnd, ReplayOptions, fixtures_dir, generate, scenarios, schema_dir};
use pretty_assertions::assert_eq;
use serde_json::Value;

fn committed() -> Vec<Transcript> {
    scenarios::all()
        .iter()
        .map(|s| ac_fixtures::load(&fixtures_dir(), s.name).unwrap())
        .collect()
}

#[test]
fn every_scenario_has_committed_files() {
    for s in scenarios::all() {
        let t = ac_fixtures::load(&fixtures_dir(), s.name).unwrap();
        assert_eq!(t.header.scenario, s.name);
        assert!(
            fixtures_dir()
                .join(format!("{}.view.json", s.name))
                .is_file()
        );
    }
}

#[test]
fn transcripts_validate_against_the_schema() {
    let schema = Schema::load(&schema_dir()).unwrap();
    let mut errs = Vec::new();
    for t in committed() {
        errs.extend(check_transcript(&schema, &t));
    }
    assert!(errs.is_empty(), "{}", errs.join("\n"));
}

#[test]
fn the_schema_check_catches_a_bad_message() {
    let schema = Schema::load(&schema_dir()).unwrap();
    let mut t = ac_fixtures::load(&fixtures_dir(), "plain_reply").unwrap();
    let mut broken = 0;
    for r in &mut t.records {
        if let Record::Message(m) = r
            && m.message["params"]["type"] == "item.completed"
        {
            m.message["params"]["data"]["item"]["status"] = Value::from(7);
            broken += 1;
        }
    }
    assert!(broken > 0);
    let errs = check_transcript(&schema, &t);
    assert!(errs.iter().any(|e| e.contains("status")), "{errs:?}");
    assert!(!ac_fixtures::typed::check_types(&t).is_empty());
}

#[test]
fn the_readme_lists_every_scenario() {
    let readme = std::fs::read_to_string(fixtures_dir().join("README.md")).unwrap();
    for s in scenarios::all() {
        assert!(
            readme.contains(&format!("| `{}` |", s.name)),
            "{} is not in fixtures/README.md",
            s.name
        );
    }
}

#[test]
fn transcripts_parse_into_the_protocol_types() {
    let mut errs = Vec::new();
    for t in committed() {
        errs.extend(ac_fixtures::typed::check_types(&t));
    }
    assert!(errs.is_empty(), "{}", errs.join("\n"));
}

#[test]
fn views_are_reproduced_by_the_mirror() {
    for t in committed() {
        let want = std::fs::read_to_string(
            fixtures_dir().join(format!("{}.view.json", t.header.scenario)),
        )
        .unwrap();
        let got = ac_fixtures::views(&t).to_json();
        assert_eq!(got, want, "{}", t.header.scenario);
        let parsed: ac_fixtures::ViewFile = serde_json::from_str(&want).unwrap();
        assert_eq!(parsed.scenario, t.header.scenario);
    }
}

#[test]
fn transcripts_round_trip_through_the_format() {
    for t in committed() {
        let text =
            std::fs::read_to_string(fixtures_dir().join(format!("{}.jsonl", t.header.scenario)))
                .unwrap();
        assert_eq!(t.to_jsonl(), text, "{}", t.header.scenario);
    }
}

/// What a scripted client sends: its recorded requests, with ids of its
/// own; requests the bridge answers itself after a reconnect are left out.
fn client_script(t: &Transcript, client: &str, cut_at: Option<&str>) -> (Vec<Value>, usize) {
    let mut sent = Vec::new();
    let mut expected_out = 0;
    let mut after_disconnect = false;
    for r in &t.records {
        match r {
            Record::Mark(m) if m.client == client => {
                if Some(m.name.as_str()) == cut_at {
                    break;
                }
                match m.kind {
                    ac_fixtures::MarkKind::Disconnect => {
                        after_disconnect = true;
                        expected_out += 3;
                    }
                    ac_fixtures::MarkKind::Closed => {
                        expected_out += 1;
                        break;
                    }
                    ac_fixtures::MarkKind::Checkpoint => {}
                }
            }
            Record::Message(m) if m.client == client && m.dir == Direction::ToServer => {
                let mut msg = m.message.clone();
                if after_disconnect && msg["method"] == "initialize" {
                    after_disconnect = false;
                    expected_out -= 1;
                    continue;
                }
                msg["id"] = Value::String(format!("caller-{}", sent.len() + 1));
                sent.push(msg);
            }
            Record::Message(m) if m.client == client => expected_out += 1,
            _ => {}
        }
    }
    (sent, expected_out)
}

fn play(t: &Transcript, client: &str, cut_at: Option<&str>) -> (ReplayEnd, Vec<Value>, Vec<Value>) {
    let (sent, expected_out) = client_script(t, client, cut_at);
    let mut input = Vec::new();
    for m in &sent {
        writeln!(input, "{m}").unwrap();
    }
    let mut output = Vec::new();
    let opts = ReplayOptions {
        client: Some(client.to_owned()),
        cut_at: cut_at.map(str::to_owned),
        ..ReplayOptions::default()
    };
    let end = ac_fixtures::replay(t, &opts, Cursor::new(input), &mut output)
        .unwrap_or_else(|e| panic!("{} as {client}: {e}", t.header.scenario));
    let out: Vec<Value> = BufReader::new(Cursor::new(output))
        .lines()
        .map(|l| serde_json::from_str(&l.unwrap()).unwrap())
        .collect();
    assert_eq!(out.len(), expected_out, "{} as {client}", t.header.scenario);
    (end, sent, out)
}

#[test]
fn the_replayer_plays_every_scenario_for_every_client() {
    for t in committed() {
        for client in t.client_labels() {
            let (end, sent, out) = play(&t, &client, None);
            assert!(
                matches!(end, ReplayEnd::Finished | ReplayEnd::Closed(_)),
                "{end:?}"
            );
            // Every request got exactly one response, carrying the caller's id.
            for m in &sent {
                let n = out.iter().filter(|o| o.get("id") == m.get("id")).count();
                let answered_by_bridge = m["method"] == "initialize" && n == 0;
                assert!(n == 1 || answered_by_bridge, "{}: {m}", t.header.scenario);
            }
        }
    }
}

#[test]
fn the_replayer_cuts_at_a_mark_and_simulates_the_bridge() {
    let t = ac_fixtures::load(&fixtures_dir(), "reconnect_replay").unwrap();
    let (end, _, out) = play(&t, "a", Some("disconnect"));
    assert_eq!(end, ReplayEnd::Cut("disconnect".into()));
    assert!(out.iter().all(|m| m["method"] != "bridge/status"));
    let (_, _, out) = play(&t, "a", None);
    let states: Vec<&Value> = out
        .iter()
        .filter(|m| m["method"] == "bridge/status")
        .map(|m| &m["params"]["state"])
        .collect();
    assert_eq!(states, ["disconnected", "connecting", "connected"]);
}

#[test]
fn the_replayer_reports_unexpected_requests() {
    let t = ac_fixtures::load(&fixtures_dir(), "plain_reply").unwrap();
    let input = "{\"jsonrpc\":\"2.0\",\"id\":7,\"method\":\"ping\",\"params\":{}}\n";
    let mut output = Vec::new();
    let err = ac_fixtures::replay(
        &t,
        &ReplayOptions::default(),
        Cursor::new(input),
        &mut output,
    )
    .unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("initialize") && msg.contains("ping"), "{msg}");
    let reply: Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(reply["id"], 7);
    assert!(
        reply["error"]["message"]
            .as_str()
            .unwrap()
            .contains("expected request `initialize`")
    );
    // Closing early is reported too.
    let err = ac_fixtures::replay(&t, &ReplayOptions::default(), Cursor::new(""), Vec::new())
        .unwrap_err();
    assert!(
        matches!(err, ac_fixtures::ReplayError::ClientClosed { .. }),
        "{err}"
    );
}

#[test]
fn generation_is_deterministic_and_matches_the_committed_files() {
    let problems = generate::check_dir(&fixtures_dir()).unwrap();
    assert!(
        problems.is_empty(),
        "run `just gen`:\n{}",
        problems.join("\n")
    );
    let again = generate::check_dir(&fixtures_dir()).unwrap();
    assert!(
        again.is_empty(),
        "a second run differs:\n{}",
        again.join("\n")
    );
}

#[test]
fn the_replayer_binary_speaks_stdio() {
    use std::process::{Command, Stdio};
    let t = ac_fixtures::load(&fixtures_dir(), "permission_allowed").unwrap();
    let (sent, expected_out) = client_script(&t, "a", None);
    let mut child = Command::new(env!("CARGO_BIN_EXE_ac-fixtures-replay"))
        .arg("permission_allowed")
        .arg("--fixtures")
        .arg(fixtures_dir())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    // One request at a time, as a client would: read until its response.
    let mut seen = 0;
    for m in &sent {
        writeln!(stdin, "{m}").unwrap();
        loop {
            let v: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
            seen += 1;
            if v.get("id") == m.get("id") {
                break;
            }
        }
    }
    drop(stdin);
    seen += lines.count();
    assert_eq!(seen, expected_out);
    assert!(child.wait().unwrap().success());
}

#[test]
fn the_replayer_refuses_a_cut_point_that_is_not_a_mark_of_the_client() {
    let t = ac_fixtures::load(&fixtures_dir(), "two_clients").unwrap();
    for (client, mark) in [("a", "no_such_mark"), ("a", "request_open_b")] {
        let opts = ReplayOptions {
            client: Some(client.into()),
            cut_at: Some(mark.into()),
            ..ReplayOptions::default()
        };
        let mut output = Vec::new();
        let err = ac_fixtures::replay(&t, &opts, Cursor::new(""), &mut output).unwrap_err();
        assert!(
            matches!(err, ac_fixtures::ReplayError::NoMark { .. }),
            "{err}"
        );
        assert!(output.is_empty());
    }
}

#[test]
fn the_schema_check_catches_a_negative_count_and_a_bare_id_prefix() {
    let schema = Schema::load(&schema_dir()).unwrap();
    let mut t = ac_fixtures::load(&fixtures_dir(), "plain_reply").unwrap();
    let mut broken = 0;
    for r in &mut t.records {
        if let Record::Message(m) = r
            && m.message["params"]["type"] == "item.completed"
        {
            m.message["params"]["seq"] = Value::from(-1);
            m.message["params"]["session_id"] = Value::from("ses_");
            broken += 1;
        }
    }
    assert!(broken > 0);
    let errs = check_transcript(&schema, &t);
    assert!(errs.iter().any(|e| e.contains("minimum")), "{errs:?}");
    assert!(errs.iter().any(|e| e.contains("`ses_`")), "{errs:?}");
}

#[test]
fn loading_a_missing_scenario_is_a_typed_error() {
    let err = ac_fixtures::load(&fixtures_dir(), "no_such_scenario").unwrap_err();
    assert!(matches!(err, ac_fixtures::LoadError::Io { .. }), "{err}");
}
