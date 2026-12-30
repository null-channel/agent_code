//! Permission and question requests.
//!
//! A permission check evaluates the rules; on `ask` it opens a permission
//! request offering allow once, allow for this session, always allow (saved
//! as a rule for the project) and deny, and waits. A declined request counts
//! as a denial, and the person's note goes to the model. An interrupt
//! withdraws the request and denies.

use ac_protocol::driver::DriverRequest;
use ac_protocol::model::{
    AnswersResolution, Liveness, PermissionOption, PermissionOptionKind, PermissionPrompt,
    PermissionRequest, Question, QuestionOption, QuestionPrompt, QuestionRequest, RequestBody,
    Resolution,
};
use ac_tools::{Permission, PermissionAsk, ToolResult};
use serde::Deserialize;
use serde_json::Value;
use tokio::sync::oneshot;

use crate::agent_loop::Loop;
use crate::core::{Pending, lock};
use crate::rules::{Effect, Rule, RuleAction};

pub(crate) const ALLOW_ONCE: &str = "allow_once";
pub(crate) const ALLOW_SESSION: &str = "allow_session";
pub(crate) const ALLOW_ALWAYS: &str = "allow_always";
pub(crate) const DENY: &str = "deny";

fn permission_options() -> Vec<PermissionOption> {
    [
        (ALLOW_ONCE, "Allow once", PermissionOptionKind::AllowOnce),
        (
            ALLOW_SESSION,
            "Allow for this session",
            PermissionOptionKind::AllowSession,
        ),
        (
            ALLOW_ALWAYS,
            "Always allow",
            PermissionOptionKind::AllowAlways,
        ),
        (DENY, "Deny", PermissionOptionKind::Deny),
    ]
    .into_iter()
    .map(|(id, label, kind)| PermissionOption {
        id: id.to_owned(),
        label: label.to_owned(),
        kind,
    })
    .collect()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct QuestionsInput {
    questions: Vec<QuestionInput>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct QuestionInput {
    #[serde(default)]
    header: Option<String>,
    question: String,
    #[serde(default)]
    options: Option<Vec<OptionInput>>,
    #[serde(default)]
    multi: bool,
    #[serde(default)]
    allow_other: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OptionInput {
    label: String,
    #[serde(default)]
    description: Option<String>,
}

impl Loop {
    /// Opens a request and waits for its resolution. `None` when the loop
    /// was interrupted first (the request is then withdrawn).
    async fn wait_for(
        &self,
        item_id: Option<&str>,
        body: RequestBody,
        options: Option<Vec<String>>,
    ) -> Option<Resolution> {
        let id = self.core.next_id();
        let (tx, rx) = oneshot::channel();
        lock(&self.core.pending).insert(id.clone(), Pending { tx, options });
        let request = DriverRequest {
            id: id.clone(),
            item_id: item_id.map(str::to_owned),
            liveness: Liveness::Live,
            body,
        };
        if self.core.emitter.request_opened(request).await.is_err() {
            lock(&self.core.pending).remove(&id);
            return None;
        }
        tokio::select! {
            r = rx => r.ok(),
            () = self.cancel.cancelled() => {
                lock(&self.core.pending).remove(&id);
                if self.core.emitter.is_request_open(&id).await {
                    let _ = self.core.emitter.request_withdrawn(&id).await;
                }
                None
            }
        }
    }

    /// Answers a tool's permission question from the rules, asking the
    /// person when they say so.
    pub(crate) async fn permit(&self, ask: PermissionAsk, item_id: Option<&str>) -> Permission {
        let action = RuleAction::from(ask.action);
        if action == RuleAction::Fetch && ask.private_network {
            // Never asked: only a rule naming the host allows it.
            let decision = self.rules().await.evaluate_private_fetch(&ask.resource);
            return match decision.effect {
                Effect::Allow => Permission::Allow,
                _ => Permission::Deny {
                    reason: Some(
                        "the host is a loopback, link-local, private-network or cloud \
                         metadata address; only a fetch rule naming this host allows it"
                            .to_owned(),
                    ),
                },
            };
        }
        self.permit_action(action, &ask.resource, &ask.title, item_id)
            .await
    }

    pub(crate) async fn permit_action(
        &self,
        action: RuleAction,
        resource: &str,
        title: &str,
        item_id: Option<&str>,
    ) -> Permission {
        let decision = self.rules().await.evaluate(action, resource);
        match decision.effect {
            Effect::Allow => return Permission::Allow,
            Effect::Deny => {
                return Permission::Deny {
                    reason: Some("a permission rule forbids it".to_owned()),
                };
            }
            Effect::Ask => {}
        }
        let options = permission_options();
        let ids = options.iter().map(|o| o.id.clone()).collect();
        let body = RequestBody::Permission(PermissionRequest {
            permission: PermissionPrompt {
                title: title.to_owned(),
                description: None,
                options,
            },
        });
        let Some(resolution) = self.wait_for(item_id, body, Some(ids)).await else {
            return Permission::Deny {
                reason: Some("the turn was interrupted".to_owned()),
            };
        };
        match resolution {
            Resolution::Option(o) => match o.option_id.as_str() {
                ALLOW_ONCE => Permission::Allow,
                ALLOW_SESSION => {
                    lock(&self.core.session_rules).push(Rule::exact(
                        action,
                        resource,
                        Effect::Allow,
                    ));
                    Permission::Allow
                }
                ALLOW_ALWAYS => {
                    let rule = Rule::exact(action, resource, Effect::Allow);
                    if let Err(e) = self.core.saved.add(rule.clone()).await {
                        tracing::error!("saving an always-allow rule failed: {e}");
                        lock(&self.core.session_rules).push(rule);
                    }
                    Permission::Allow
                }
                _ => Permission::Deny {
                    reason: o.note.or_else(|| Some("the person denied it".to_owned())),
                },
            },
            Resolution::Declined(d) => Permission::Deny {
                reason: d.note.or_else(|| Some("the person declined".to_owned())),
            },
            _ => Permission::Deny {
                reason: Some("the person declined".to_owned()),
            },
        }
    }

    /// The host validates the structured proposal and builds the actual
    /// permission card. The worker never chooses the lifetime of a grant.
    pub(crate) async fn request_access(&self, input: Value, item_id: &str) -> ToolResult {
        if !self.core.driver.request_access || input.to_string().len() > 4096 {
            return ToolResult::error("Invalid sandbox access request.");
        }
        let options = vec![
            PermissionOption {
                id: "access.deny".into(),
                label: "Deny".into(),
                kind: PermissionOptionKind::Deny,
            },
            PermissionOption {
                id: "access.temporary".into(),
                label: "Grant temporarily".into(),
                kind: PermissionOptionKind::AllowSession,
            },
            PermissionOption {
                id: "access.project".into(),
                label: "Add to project".into(),
                kind: PermissionOptionKind::AllowAlways,
            },
        ];
        let ids = options.iter().map(|o| o.id.clone()).collect();
        let body = RequestBody::Permission(PermissionRequest {
            permission: PermissionPrompt {
                title: "Sandbox access".into(),
                description: Some(input.to_string()),
                options,
            },
        });
        match self.wait_for(Some(item_id), body, Some(ids)).await {
            Some(Resolution::Option(o))
                if matches!(o.option_id.as_str(), "access.temporary" | "access.project") =>
            {
                ToolResult::text(
                    "Approved for the next turn. Finish this turn now. The daemon will reopen the sandbox before the next prompt. Do not retry until then.",
                )
            }
            None => ToolResult::cancelled(),
            Some(Resolution::Option(o)) => {
                ToolResult::error(o.note.unwrap_or_else(|| "Access denied.".into()))
            }
            _ => ToolResult::error("Access denied."),
        }
    }

    /// The question tool: asks the person and returns the answers as text.
    pub(crate) async fn ask_questions(&self, input: Value, item_id: &str) -> ToolResult {
        let input: QuestionsInput = match serde_json::from_value(input) {
            Ok(i) => i,
            Err(e) => {
                return ToolResult::error(format!(
                    "Invalid input: {e}\nCheck the `question` tool's input schema."
                ));
            }
        };
        if input.questions.is_empty() {
            return ToolResult::error("Ask at least one question.");
        }
        let questions: Vec<Question> = input
            .questions
            .iter()
            .enumerate()
            .map(|(i, q)| Question {
                id: format!("q{}", i + 1),
                header: q.header.clone(),
                text: q.question.clone(),
                options: q.options.as_ref().map(|opts| {
                    opts.iter()
                        .enumerate()
                        .map(|(j, o)| QuestionOption {
                            id: format!("o{}", j + 1),
                            label: o.label.clone(),
                            description: o.description.clone(),
                        })
                        .collect()
                }),
                multi: q.multi,
                allow_other: q.allow_other,
                secret: false,
            })
            .collect();
        let body = RequestBody::Question(QuestionRequest {
            question: QuestionPrompt {
                questions: questions.clone(),
            },
        });
        match self.wait_for(Some(item_id), body, None).await {
            None => ToolResult::cancelled(),
            Some(Resolution::Answers(a)) => ToolResult::text(render_answers(&questions, &a)),
            Some(Resolution::Declined(d)) => {
                let mut text = "The person dismissed the questions without answering.".to_owned();
                if let Some(n) = d.note {
                    text.push_str(&format!(" Their note: {n}"));
                }
                ToolResult::text(text)
            }
            Some(_) => ToolResult::text("The person dismissed the questions without answering."),
        }
    }
}

fn render_answers(questions: &[Question], a: &AnswersResolution) -> String {
    let mut out = String::new();
    for q in questions {
        out.push_str(&format!("Q: {}\nA: ", q.text));
        match a.answers.get(&q.id) {
            None => out.push_str("(skipped)"),
            Some(ans) => {
                let mut parts: Vec<String> = ans
                    .option_ids
                    .iter()
                    .filter_map(|id| {
                        q.options
                            .as_ref()
                            .and_then(|o| o.iter().find(|o| &o.id == id))
                            .map(|o| o.label.clone())
                    })
                    .collect();
                if let Some(t) = &ans.text {
                    parts.push(t.clone());
                }
                if parts.is_empty() {
                    out.push_str("(no answer)");
                } else {
                    out.push_str(&parts.join(", "));
                }
            }
        }
        out.push('\n');
    }
    out.trim_end().to_owned()
}
