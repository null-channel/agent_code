//! The mock agent the recorder uses: the built-in scripts, each step
//! preceded by a short pause (and one more at the end).
//!
//! Why: the server answers a request on the connection's task while the
//! session's actor goes on publishing events, and both wait on the store's
//! threads, so a response could land before or after the agent's next event
//! depending on how busy the machine is. Under the paused clock a pause is
//! an idle point: everything already triggered (the response included)
//! finishes before the next step runs. The recorder also lets the server
//! settle (one virtual millisecond) before each request it sends. With
//! both, every transcript has one possible order. The step pause is much
//! longer than the recorder's settle, so the two never fall on the same
//! instant.
//!
//! Content is unchanged: the same items, text, requests and usage as the
//! built-in scripts; only virtual time advances by [`STEP_PAUSE_MS`] per
//! step.

use ac_driver_api::mock::library;
use ac_driver_api::mock::{MockSettings, Script, Step};
use serde_json::Value;

/// The pause before each step, in milliseconds.
pub const STEP_PAUSE_MS: u64 = 20;

fn pace_steps(steps: Vec<Step>) -> Vec<Step> {
    let mut out = Vec::with_capacity(steps.len() * 2);
    for step in steps {
        out.push(Step::Sleep { ms: STEP_PAUSE_MS });
        out.push(match step {
            Step::Request {
                request,
                on,
                otherwise,
            } => Step::Request {
                request,
                on: on.into_iter().map(|(k, v)| (k, pace_steps(v))).collect(),
                otherwise: pace_steps(otherwise),
            },
            other => other,
        });
    }
    out
}

/// A built-in script with a pause before every step and at the end.
pub fn paced(script: Script) -> Script {
    let mut steps = pace_steps(script.steps);
    steps.push(Step::Sleep { ms: STEP_PAUSE_MS });
    Script { steps, ..script }
}

/// Agent settings for the mock: every built-in script, paced, under its
/// own name.
pub fn mock_settings() -> Value {
    let mut settings = MockSettings::default();
    for name in library::names() {
        if let Some(s) = library::get(name) {
            settings.scripts.insert((*name).to_owned(), paced(s));
        }
    }
    Value::Object(settings.to_agent_settings())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_step_and_branch_is_paced() {
        let s = paced(library::get("permission").unwrap());
        assert!(matches!(s.steps.first(), Some(Step::Sleep { .. })));
        assert!(matches!(s.steps.last(), Some(Step::Sleep { .. })));
        for pair in s.steps.chunks(2).filter(|c| c.len() == 2) {
            assert!(matches!(pair[0], Step::Sleep { .. }));
            if let Step::Request { on, .. } = &pair[1] {
                assert!(
                    on.values()
                        .all(|b| matches!(b.first(), Some(Step::Sleep { .. })))
                );
            }
        }
        let v = mock_settings();
        assert_eq!(
            v["scripts"].as_object().unwrap().len(),
            library::names().len()
        );
    }
}
