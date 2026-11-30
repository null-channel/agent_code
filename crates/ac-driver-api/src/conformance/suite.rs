//! [`run_suite`]: drives a driver through every scenario and validates
//! each session.

use ac_protocol::driver::{DriverErrorCode, DriverEvent};
use ac_protocol::model::{
    Answer, AnswersResolution, ContentBlock, DeclinedResolution, OptionResolution,
    PermissionOptionKind, RequestBody, Resolution, StopReason,
};

use super::caps;
use super::run::{
    CaseReport, Outcome, Run, SuiteConfig, SuiteReport, expect_error, expect_unsupported,
};
use crate::driver::Driver;

pub(super) const UNKNOWN: &str = "conformance-unknown-id";

/// Runs every case against `driver` and returns the report. Each case opens
/// its own session(s) and closes them; every session's events are checked
/// with the [`super::Validator`], calls included.
///
/// Cases: `open`, `turns`, `overlap`, `interrupt`, `close_during_turn`,
/// `permission`, `question`, `steer`, `fork`, `rewind`, `resume`,
/// `set_config`, `images`. A case whose trigger or capability is missing is
/// skipped; an optional method the driver does not declare must return
/// `unsupported` naming its capability.
pub async fn run_suite(driver: &dyn Driver, cfg: &SuiteConfig) -> SuiteReport {
    let mut report = SuiteReport::default();
    macro_rules! case {
        ($name:literal, $($f:ident)::+) => {
            let outcome = $($f)::+(driver, cfg).await;
            report.cases.push(CaseReport {
                name: $name,
                outcome,
            });
        };
    }
    case!("open", open);
    case!("turns", turns);
    case!("overlap", overlap);
    case!("interrupt", interrupt);
    case!("close_during_turn", close_during_turn);
    case!("permission", permission);
    case!("question", question);
    case!("steer", steer);
    case!("fork", caps::fork);
    case!("rewind", caps::rewind);
    case!("resume", caps::resume);
    case!("set_config", caps::set_config);
    case!("images", caps::images);
    report
}

pub(super) fn outcome(failures: Vec<String>) -> Outcome {
    if failures.is_empty() {
        Outcome::Passed
    } else {
        Outcome::Failed(failures)
    }
}

pub(super) fn skip(why: &str) -> Outcome {
    Outcome::Skipped(why.to_owned())
}

pub(super) async fn session(driver: &dyn Driver, cfg: &SuiteConfig) -> Result<Run, Outcome> {
    let mut params = cfg.open.clone();
    params.resume = None;
    Run::open(driver, cfg, params)
        .await
        .map_err(|e| Outcome::Failed(vec![e]))
}

macro_rules! open_or_return {
    ($driver:expr, $cfg:expr) => {
        match session($driver, $cfg).await {
            Ok(r) => r,
            Err(o) => return o,
        }
    };
}

async fn open(driver: &dyn Driver, cfg: &SuiteConfig) -> Outcome {
    let mut run = open_or_return!(driver, cfg);
    if !run.caps.resume && run.ready.resume_token.is_some() {
        run.fail("`ready` has a resume token but `resume` is not declared");
    }
    outcome(run.finish().await)
}

async fn turns(driver: &dyn Driver, cfg: &SuiteConfig) -> Outcome {
    let mut run = open_or_return!(driver, cfg);
    let a = run.plain_turn(cfg.plain.clone()).await;
    let b = run.plain_turn(cfg.plain.clone()).await;
    if a.is_some() && a == b {
        run.fail("two turns had the same id");
    }
    outcome(run.finish().await)
}

async fn overlap(driver: &dyn Driver, cfg: &SuiteConfig) -> Outcome {
    let Some(long) = cfg.long.clone() else {
        return skip("no `long` trigger");
    };
    let mut run = open_or_return!(driver, cfg);
    if run.start_turn(long, "long").await.is_some() {
        let r = run.start(cfg.plain.clone()).await;
        expect_error(
            &mut run.failures,
            "start_turn while a turn runs",
            r,
            DriverErrorCode::InvalidState,
        );
        interrupt_and_wait(&mut run).await;
    }
    outcome(run.finish().await)
}

async fn interrupt_and_wait(run: &mut Run) -> Option<StopReason> {
    let r = match run.session() {
        Ok(s) => s.interrupt().await,
        Err(e) => Err(e),
    };
    if let Err(e) = r {
        run.fail(format!("interrupt failed: {e}"));
        return None;
    }
    run.turn_end().await.map(|t| t.stop_reason)
}

async fn interrupt(driver: &dyn Driver, cfg: &SuiteConfig) -> Outcome {
    let Some(long) = cfg.long.clone() else {
        return skip("no `long` trigger");
    };
    let mut run = open_or_return!(driver, cfg);
    if let Ok(s) = run.session()
        && let Err(e) = s.interrupt().await
    {
        run.fail(format!("interrupt with no turn running failed: {e}"));
    }
    if run.start_turn(long, "long").await.is_some() {
        match interrupt_and_wait(&mut run).await {
            Some(StopReason::Interrupted) | None => {}
            Some(other) => run.fail(format!("interrupted turn ended with `{other}`")),
        }
        run.plain_turn(cfg.plain.clone()).await;
    }
    outcome(run.finish().await)
}

async fn close_during_turn(driver: &dyn Driver, cfg: &SuiteConfig) -> Outcome {
    let Some(long) = cfg.long.clone() else {
        return skip("no `long` trigger");
    };
    let mut run = open_or_return!(driver, cfg);
    run.start_turn(long, "long").await;
    // `finish` closes; the validator then requires the turn to have ended
    // before `close` returned and nothing to follow it.
    outcome(run.finish().await)
}

/// Waits for a request of the wanted kind; returns it.
async fn wait_request(run: &mut Run, question: bool) -> Option<ac_protocol::driver::DriverRequest> {
    let what = if question {
        "question request"
    } else {
        "permission request"
    };
    match run
        .wait_for(what, |e| match e {
            DriverEvent::RequestOpened(r) => {
                matches!(r.request.body, RequestBody::Question(_)) == question
            }
            _ => false,
        })
        .await
    {
        Some(DriverEvent::RequestOpened(r)) => Some(r.request),
        _ => None,
    }
}

async fn permission(driver: &dyn Driver, cfg: &SuiteConfig) -> Outcome {
    let Some(trigger) = cfg.permission.clone() else {
        return skip("no `permission` trigger");
    };
    let mut run = open_or_return!(driver, cfg);
    // Allowed.
    if run
        .start_turn(trigger.clone(), "permission")
        .await
        .is_some()
        && let Some(req) = wait_request(&mut run, false).await
    {
        let r = match run.session() {
            Ok(s) => {
                s.resolve_request(UNKNOWN, Resolution::Declined(Default::default()))
                    .await
            }
            Err(e) => Err(e),
        };
        expect_error(
            &mut run.failures,
            "resolving an unknown request",
            r,
            DriverErrorCode::NotFound,
        );
        let RequestBody::Permission(p) = &req.body else {
            return Outcome::Failed(vec!["expected a permission request".into()]);
        };
        let allow = p
            .permission
            .options
            .iter()
            .find(|o| {
                matches!(
                    o.kind,
                    PermissionOptionKind::AllowOnce
                        | PermissionOptionKind::AllowSession
                        | PermissionOptionKind::AllowAlways
                )
            })
            .or(p.permission.options.first());
        if let Some(opt) = allow {
            let res = Resolution::Option(OptionResolution {
                option_id: opt.id.clone(),
                note: None,
            });
            if let Err(e) = run.resolve(&req.id, res).await {
                run.fail(format!("resolving with option `{}` failed: {e}", opt.id));
            }
        }
        run.turn_end().await;
    }
    // Declined.
    if run
        .start_turn(trigger.clone(), "permission")
        .await
        .is_some()
        && let Some(req) = wait_request(&mut run, false).await
    {
        let res = Resolution::Declined(DeclinedResolution { note: None });
        if let Err(e) = run.resolve(&req.id, res).await {
            run.fail(format!("declining failed: {e}"));
        }
        run.turn_end().await;
    }
    // Interrupted while waiting: the request is withdrawn (checked by the
    // validator through the request lifecycle).
    if run.start_turn(trigger, "permission").await.is_some()
        && wait_request(&mut run, false).await.is_some()
    {
        interrupt_and_wait(&mut run).await;
    }
    outcome(run.finish().await)
}

async fn question(driver: &dyn Driver, cfg: &SuiteConfig) -> Outcome {
    let Some(trigger) = cfg.question.clone() else {
        return skip("no `question` trigger");
    };
    let mut run = open_or_return!(driver, cfg);
    if !run.caps.questions {
        run.finish().await;
        return skip("`questions` not declared");
    }
    if run.start_turn(trigger.clone(), "question").await.is_some()
        && let Some(req) = wait_request(&mut run, true).await
    {
        let RequestBody::Question(q) = &req.body else {
            return Outcome::Failed(vec!["expected a question request".into()]);
        };
        let answers = q
            .question
            .questions
            .iter()
            .map(|question| {
                let answer = match question.options.as_ref().and_then(|o| o.first()) {
                    Some(o) => Answer {
                        option_ids: vec![o.id.clone()],
                        text: None,
                    },
                    None => Answer {
                        option_ids: vec![],
                        text: Some("ok".into()),
                    },
                };
                (question.id.clone(), answer)
            })
            .collect();
        let res = Resolution::Answers(AnswersResolution { answers });
        if let Err(e) = run.resolve(&req.id, res).await {
            run.fail(format!("answering failed: {e}"));
        }
        run.turn_end().await;
    }
    if run.start_turn(trigger, "question").await.is_some()
        && let Some(req) = wait_request(&mut run, true).await
    {
        if let Err(e) = run
            .resolve(&req.id, Resolution::Declined(Default::default()))
            .await
        {
            run.fail(format!("declining a question failed: {e}"));
        }
        run.turn_end().await;
    }
    outcome(run.finish().await)
}

async fn steer(driver: &dyn Driver, cfg: &SuiteConfig) -> Outcome {
    let mut run = open_or_return!(driver, cfg);
    let input = || vec![ContentBlock::text("also check the docs")];
    if !run.caps.steer {
        let r = match run.session() {
            Ok(s) => s.steer(input()).await,
            Err(e) => Err(e),
        };
        expect_unsupported(&mut run.failures, "steer", r, "steer");
        return outcome(run.finish().await);
    }
    let r = match run.session() {
        Ok(s) => s.steer(input()).await,
        Err(e) => Err(e),
    };
    expect_error(
        &mut run.failures,
        "steer with no turn running",
        r,
        DriverErrorCode::InvalidState,
    );
    let Some(long) = cfg.long.clone() else {
        run.finish().await;
        return skip("no `long` trigger to steer");
    };
    if run.start_turn(long, "long").await.is_some() {
        let r = match run.session() {
            Ok(s) => s.steer(input()).await,
            Err(e) => Err(e),
        };
        if let Err(e) = r {
            run.fail(format!("steer during a turn failed: {e}"));
        }
        interrupt_and_wait(&mut run).await;
    }
    outcome(run.finish().await)
}
