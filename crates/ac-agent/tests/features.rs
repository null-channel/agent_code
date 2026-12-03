//! Questions, plans, subagents, steering, interrupts, resume, fork, rewind
//! and compaction.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use ac_agent::{AgentDefinition, AgentMode};
use ac_llm::{ContentBlock, ModelRequest};
use ac_protocol::driver::DriverEvent;
use ac_protocol::model::{
    Answer, AnswersResolution, ContentBlock as UserBlock, ItemBody, ItemStatus, NoticeCode,
    PermissionMode, RequestBody, Resolution, StopReason, ToolKind,
};
use common::*;
use serde_json::json;

fn turn_id(events: &[DriverEvent]) -> String {
    events
        .iter()
        .find_map(|e| match e {
            DriverEvent::TurnStarted(t) => Some(t.turn_id.clone()),
            _ => None,
        })
        .unwrap()
}

/// All user text in a request.
fn all_user_text(req: &ModelRequest) -> String {
    req.messages
        .iter()
        .filter(|m| m.role == ac_llm::Role::User)
        .flat_map(|m| m.content.iter())
        .filter_map(|b| match b {
            ContentBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[tokio::test(flavor = "multi_thread")]
async fn question_tool_opens_a_question_request() {
    let provider = FakeProvider::queue(vec![
        call(
            "q1",
            "question",
            json!({"questions": [
                {"header": "Branch", "question": "Which branch?", "options": [{"label": "main"}, {"label": "dev"}]},
                {"question": "Anything else?"}
            ]}),
        ),
        text("thanks"),
    ]);
    let bed = Bed::new(provider.clone());
    let mut s = bed.open(json!({})).await;
    assert!(s.caps.questions);
    s.start("ask me").await;
    let req = s.wait_request().await;
    let RequestBody::Question(q) = &req.body else {
        panic!("not a question");
    };
    assert_eq!(q.question.questions.len(), 2);
    assert_eq!(q.question.questions[0].header.as_deref(), Some("Branch"));
    let answers = BTreeMap::from([
        (
            "q1".to_owned(),
            Answer {
                option_ids: vec!["o2".into()],
                text: None,
            },
        ),
        (
            "q2".to_owned(),
            Answer {
                option_ids: vec![],
                text: Some("no".into()),
            },
        ),
    ]);
    s.resolve(&req.id, Resolution::Answers(AnswersResolution { answers }))
        .await;
    s.turn_end().await;
    let r = results(&provider.requests()[1]);
    assert!(!r[0].2);
    assert_eq!(r[0].1, "Q: Which branch?\nA: dev\nQ: Anything else?\nA: no");
    s.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn todo_calls_become_one_plan_item_per_turn() {
    let provider = FakeProvider::queue(vec![
        call(
            "p1",
            "todo",
            json!({"todos": [{"text": "read", "status": "in_progress"}, {"text": "fix", "status": "pending"}]}),
        ),
        call(
            "p2",
            "todo",
            json!({"todos": [{"text": "read", "status": "completed"}, {"text": "fix", "status": "in_progress"}]}),
        ),
        text("planned"),
    ]);
    let bed = Bed::new(provider);
    let mut s = bed.open(json!({})).await;
    assert!(s.caps.plan);
    let events = s.turn("plan it").await;
    let plan_started: Vec<_> = events
        .iter()
        .filter(|e| matches!(e, DriverEvent::ItemStarted(i) if matches!(i.item.body, ItemBody::Plan(_))))
        .collect();
    assert_eq!(plan_started.len(), 1);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, DriverEvent::ItemUpdated(u)
        if matches!(&u.patch.body, Some(ItemBody::Plan(p)) if p.entries[1].text == "fix")))
    );
    let done = events.iter().find_map(|e| match e {
        DriverEvent::ItemCompleted(i) => match &i.item.body {
            ItemBody::Plan(p) => Some((i.item.status.clone(), p.clone())),
            _ => None,
        },
        _ => None,
    });
    let (status, plan) = done.unwrap();
    assert_eq!(status, ItemStatus::Completed);
    assert_eq!(
        plan.entries[0].status,
        ac_protocol::model::PlanEntryStatus::Completed
    );
    s.finish().await;
}

fn helper() -> AgentDefinition {
    AgentDefinition {
        id: "helper".into(),
        description: Some("Finds things.".into()),
        model: None,
        effort: Some("low".into()),
        mode: AgentMode::Subagent,
        permission_mode: Some(PermissionMode::Plan),
        permissions: vec![],
        mcp: None,
        prompt: "You help.".into(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn task_runs_a_subagent_in_a_child_loop() {
    let provider = FakeProvider::new(|req| {
        let child = req
            .system
            .as_deref()
            .unwrap_or_default()
            .starts_with("You help.");
        match (child, ends_with_results(req)) {
            (true, false) => call("k1", "glob", json!({"pattern": "*"})),
            (true, true) => text("found it in a.txt"),
            (false, false) => call(
                "t1",
                "task",
                json!({"agent": "helper", "prompt": "find it", "description": "search"}),
            ),
            (false, true) => text("the helper found it"),
        }
    });
    let bed = Bed::with_agents(provider.clone(), vec![helper()]);
    bed.write("a.txt", "x");
    let mut s = bed.open(json!({"permission_mode": "full_access"})).await;
    assert!(s.caps.subagents);
    let events = s.turn("find it").await;
    assert_eq!(completed_turn(&events).stop_reason, StopReason::EndTurn);
    let task_item = tool_items(&events)
        .into_iter()
        .find(|i| matches!(&i.body, ItemBody::ToolCall(t) if t.tool.kind == ToolKind::Subagent))
        .unwrap();
    assert_eq!(task_item.status, ItemStatus::Completed);
    // The child's items carry the task call as parent.
    let children: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            DriverEvent::ItemStarted(i)
                if i.item.parent_id.as_deref() == Some(task_item.id.as_str()) =>
            {
                Some(i.item.clone())
            }
            _ => None,
        })
        .collect();
    assert!(
        children
            .iter()
            .any(|c| matches!(&c.body, ItemBody::ToolCall(t) if t.tool.name == "glob"))
    );
    let reqs = provider.requests();
    let child_reqs: Vec<_> = reqs
        .iter()
        .filter(|r| {
            r.system
                .as_deref()
                .unwrap_or_default()
                .starts_with("You help.")
        })
        .collect();
    assert_eq!(child_reqs.len(), 2);
    assert_eq!(child_reqs[0].effort, Some(ac_llm::Effort::Low));
    assert!(last_user_text(child_reqs[0]).contains("find it"));
    // The child runs in plan mode (stricter than full access) and cannot
    // nest further: no write, no bash, no task.
    let names: Vec<&str> = child_reqs[0]
        .tools
        .iter()
        .map(|t| t.name.as_str())
        .collect();
    assert!(
        !names.contains(&"write") && !names.contains(&"task"),
        "{names:?}"
    );
    // The parent sees the child's answer.
    let r = results(reqs.last().unwrap());
    assert_eq!(r[0].1, "found it in a.txt");
    // Usage counts the child's requests too.
    let u = completed_turn(&events).usage.clone().unwrap();
    assert_eq!(u.tokens.unwrap().input, Some(400));
    s.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn steering_is_added_after_the_tool_results() {
    let provider = FakeProvider::queue(vec![
        call("c1", "bash", json!({"command": "sleep 0.5"})),
        text("ok, also the docs"),
    ]);
    let bed = Bed::new(provider.clone());
    let mut s = bed.open(json!({"permission_mode": "full_access"})).await;
    s.start("work").await;
    s.wait_for(|e| matches!(e, DriverEvent::ItemStarted(i) if matches!(i.item.body, ItemBody::ToolCall(_))))
        .await;
    s.session()
        .steer(vec![UserBlock::text("also check the docs")])
        .await
        .unwrap();
    s.turn_end().await;
    let reqs = provider.requests();
    let last = reqs[1].messages.last().unwrap();
    assert!(matches!(&last.content[0], ContentBlock::ToolResult { .. }));
    assert!(
        matches!(&last.content[1], ContentBlock::Text { text } if text == "also check the docs")
    );
    // Steering without a turn is refused.
    let err = s
        .session()
        .steer(vec![UserBlock::text("x")])
        .await
        .unwrap_err();
    assert_eq!(
        err.code(),
        ac_protocol::driver::DriverErrorCode::InvalidState
    );
    s.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn steering_before_the_final_reply_continues_the_turn() {
    // The first reply is held back until the test has steered.
    let (release, hold) = std::sync::mpsc::channel::<()>();
    let hold = std::sync::Mutex::new(hold);
    let mut n = 0;
    let provider = FakeProvider::new(move |_| {
        n += 1;
        if n == 1 {
            let _ = hold.lock().unwrap().recv();
            text("first")
        } else {
            text("second")
        }
    });
    let bed = Bed::new(provider.clone());
    let mut s = bed.open(json!({})).await;
    s.start("first").await;
    while provider.requests().is_empty() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    s.session()
        .steer(vec![UserBlock::text("and more")])
        .await
        .unwrap();
    release.send(()).unwrap();
    let events = s.turn_end().await;
    assert_eq!(completed_turn(&events).stop_reason, StopReason::EndTurn);
    let reqs = provider.requests();
    assert_eq!(reqs.len(), 2);
    assert_eq!(last_user_text(&reqs[1]), "and more");
    s.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn steering_left_by_an_interrupted_turn_goes_into_the_next() {
    let provider = FakeProvider::queue(vec![Reply::Hang, text("second")]);
    let bed = Bed::new(provider.clone());
    let mut s = bed.open(json!({})).await;
    s.start("first").await;
    s.wait_for(|e| matches!(e, DriverEvent::ItemDelta(_))).await;
    s.session()
        .steer(vec![UserBlock::text("more")])
        .await
        .unwrap();
    s.session().interrupt().await.unwrap();
    s.turn_end().await;
    s.turn("next").await;
    let reqs = provider.requests();
    assert!(all_user_text(reqs.last().unwrap()).contains("more"));
    s.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn interrupt_in_the_middle_of_a_stream() {
    let provider = FakeProvider::queue(vec![Reply::Hang, text("fresh")]);
    let bed = Bed::new(provider.clone());
    let mut s = bed.open(json!({})).await;
    s.start("talk").await;
    s.wait_for(|e| matches!(e, DriverEvent::ItemDelta(_))).await;
    s.session().interrupt().await.unwrap();
    let events = s.turn_end().await;
    assert_eq!(completed_turn(&events).stop_reason, StopReason::Interrupted);
    assert!(events.iter().any(|e| matches!(e, DriverEvent::ItemCompleted(i)
        if matches!(i.item.body, ItemBody::AgentMessage(_)) && i.item.status == ItemStatus::Cancelled)));
    let events = s.turn("again").await;
    assert_eq!(completed_turn(&events).stop_reason, StopReason::EndTurn);
    s.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn interrupt_in_the_middle_of_a_tool() {
    let provider = FakeProvider::queue(vec![
        call("c1", "bash", json!({"command": "sleep 30"})),
        text("after"),
    ]);
    let bed = Bed::new(provider.clone());
    let mut s = bed.open(json!({"permission_mode": "full_access"})).await;
    s.start("sleep").await;
    s.wait_for(|e| matches!(e, DriverEvent::ItemUpdated(_)))
        .await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let t = Instant::now();
    s.session().interrupt().await.unwrap();
    let events = s.turn_end().await;
    assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
    assert_eq!(completed_turn(&events).stop_reason, StopReason::Interrupted);
    let all = s.events.clone();
    let item = tool_items(&all).pop().unwrap();
    assert_eq!(item.status, ItemStatus::Cancelled);
    // The call got a result, so the next request is valid.
    s.turn("go on").await;
    let reqs = provider.requests();
    let has_result = reqs[1].messages.iter().any(|m| {
        m.content.iter().any(|b| matches!(b, ContentBlock::ToolResult { call_id, is_error: true, .. } if call_id == "c1"))
    });
    assert!(has_result);
    s.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn resumes_from_the_state_directory_in_a_new_driver() {
    let provider = FakeProvider::new(|req| {
        text(&format!(
            "reply to {}",
            last_user_text(req).lines().last().unwrap_or_default()
        ))
    });
    let bed = Bed::new(provider.clone());
    let mut s = bed.open(json!({})).await;
    s.turn("remember 42").await;
    let token = s.token.clone().unwrap();
    s.finish().await;

    let driver = Bed::driver(&provider, bed.state.path(), Vec::new());
    let mut params = bed.params(json!({}));
    params.resume = Some(token);
    let mut s = S::open(&driver, params).await;
    s.turn("what was it?").await;
    let last = provider.requests().pop().unwrap();
    assert_eq!(last.messages.len(), 3);
    assert!(all_user_text(&last).contains("remember 42"));
    s.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn fork_and_rewind_cut_the_conversation() {
    let provider = FakeProvider::new(|_| text("ok"));
    let bed = Bed::new(provider.clone());
    let mut s = bed.open(json!({})).await;
    let one = turn_id(&s.turn("ONE").await);
    let two = turn_id(&s.turn("TWO").await);

    let token = s.session().fork(Some(&one)).await.unwrap();
    let mut params = bed.params(json!({}));
    params.resume = Some(token);
    let mut f = S::open(&bed.driver, params).await;
    f.turn("THREE").await;
    let req = provider.requests().pop().unwrap();
    let text = all_user_text(&req);
    assert!(text.contains("ONE") && !text.contains("TWO") && text.contains("THREE"));
    f.finish().await;

    s.session().rewind(&two).await.unwrap();
    s.turn("FOUR").await;
    let text = all_user_text(&provider.requests().pop().unwrap());
    assert!(text.contains("ONE") && !text.contains("TWO") && text.contains("FOUR"));
    let err = s.session().rewind(&two).await.unwrap_err();
    assert_eq!(err.code(), ac_protocol::driver::DriverErrorCode::NotFound);
    s.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn compacts_when_over_the_budget() {
    let provider = FakeProvider::new(|req| {
        if last_user_text(req).contains("Write that summary now") {
            text("SUMMARY: the person sent a long text")
        } else {
            text("noted")
        }
    });
    let bed = Bed::new(provider.clone());
    let settings = json!({"limits": {"context_tokens": 400, "keep_recent_turns": 1}});
    let mut s = bed.open(settings).await;
    let first = turn_id(&s.turn(&"long text ".repeat(200)).await);
    let events = s.turn("short").await;
    assert!(
        events
            .iter()
            .any(|e| matches!(e, DriverEvent::ItemCompleted(i)
        if matches!(&i.item.body, ItemBody::Notice(n) if n.code == NoticeCode::Compaction)))
    );
    let reqs = provider.requests();
    assert_eq!(reqs.len(), 3, "turn one, the summary, turn two");
    let summary_req = &reqs[1];
    // The summary request extends the old history (append only).
    assert_eq!(summary_req.messages[..1], reqs[0].messages[..]);
    assert_eq!(summary_req.messages.len(), 3);
    let main = &reqs[2];
    assert_eq!(main.messages.len(), 2);
    assert!(last_user_text(main).contains("short"));
    assert!(all_user_text(main).contains("SUMMARY: the person sent a long text"));
    assert!(!all_user_text(main).contains("long text long text"));
    // The summary request's usage counts toward the turn.
    let u = completed_turn(&events).usage.clone().unwrap();
    assert_eq!(u.tokens.unwrap().input, Some(200));

    // The old history was kept: rewinding to turn one restores it.
    s.session().rewind(&first).await.unwrap();
    s.turn("again").await;
    let last = provider.requests().pop().unwrap();
    assert_eq!(last.messages.len(), 1);
    s.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn model_and_effort_changes_apply_next_turn() {
    let provider = FakeProvider::new(|_| text("ok"));
    let bed = Bed::new(provider.clone());
    let mut s = bed.open(json!({})).await;
    let models: Vec<_> = s.caps.config[0]
        .choices
        .iter()
        .map(|c| c.label.clone())
        .collect();
    assert_eq!(models, ["fake/claude-opus-5-5", "fake/small"]);
    let e = s
        .session()
        .set_config("model", "fake/small".into())
        .await
        .unwrap();
    assert_eq!(e, ac_protocol::model::ConfigEffect::NextTurn);
    s.session()
        .set_config("effort", "max".into())
        .await
        .unwrap();
    let err = s
        .session()
        .set_config("effort", "huge".into())
        .await
        .unwrap_err();
    assert_eq!(
        err.code(),
        ac_protocol::driver::DriverErrorCode::InvalidParams
    );
    s.turn("hi").await;
    let req = provider.requests().pop().unwrap();
    assert_eq!(req.model, "small");
    assert_eq!(req.effort, Some(ac_llm::Effort::Max));
    s.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn system_prompt_replaces_the_default_and_includes_agents_md() {
    let provider = FakeProvider::new(|_| text("ok"));
    let bed = Bed::new(provider.clone());
    bed.write("AGENTS.md", "Always use tabs.");
    let mut params = bed.params(json!({}));
    params.system_prompt = Some("You review code.".into());
    let mut s = bed.open_with(params).await;
    assert_eq!(
        s.caps.system_prompt,
        ac_protocol::model::SystemPrompt::Replace
    );
    s.turn("hi").await;
    let sys = provider.requests()[0].system.clone().unwrap();
    assert!(sys.starts_with("You review code."));
    assert!(sys.contains("Always use tabs."));
    s.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn images_reach_the_model() {
    let provider = FakeProvider::new(|_| text("a pixel"));
    let bed = Bed::new(provider.clone());
    let mut s = bed.open(json!({})).await;
    s.start_blocks(vec![
        UserBlock::text("what is this?"),
        UserBlock::Image(ac_protocol::model::ImageBlock {
            media_type: "image/png".into(),
            data: Some("iVBORw0KGgo=".into()),
            size: None,
        }),
    ])
    .await;
    s.turn_end().await;
    let req = provider.requests().pop().unwrap();
    assert!(
        req.messages[0]
            .content
            .iter()
            .any(|b| matches!(b, ContentBlock::Image { .. }))
    );
    s.finish().await;
}
