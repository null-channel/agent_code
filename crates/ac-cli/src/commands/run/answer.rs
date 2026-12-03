//! How `run` answers a request: by the policy flags, or not at all.

use std::collections::BTreeMap;

use ac_protocol::model::{
    Answer, AnswersResolution, DeclinedResolution, OptionResolution, PermissionOptionKind, Request,
    RequestBody, Resolution,
};

use crate::cli::{PermissionPolicy, QuestionPolicy};

/// What to do with an open request.
#[derive(Debug, Clone, PartialEq)]
pub enum Decision {
    /// Respond with this.
    Answer(Resolution),
    /// Stop the turn, saying why and which flag would have answered.
    Stop(String),
}

/// Decides how to answer `r` under the given policies.
pub fn decide(
    r: &Request,
    permission: Option<PermissionPolicy>,
    question: Option<QuestionPolicy>,
) -> Decision {
    match &r.body {
        RequestBody::Permission(p) => {
            let title = &p.permission.title;
            let Some(policy) = permission else {
                return Decision::Stop(format!(
                    "the agent asked for permission: {title}. Rerun with `--permission allow` or \
                     `--permission deny` to answer such requests."
                ));
            };
            let wanted: &[PermissionOptionKind] = match policy {
                PermissionPolicy::Allow => &[
                    PermissionOptionKind::AllowOnce,
                    PermissionOptionKind::AllowSession,
                    PermissionOptionKind::AllowAlways,
                ],
                PermissionPolicy::Deny => {
                    &[PermissionOptionKind::Deny, PermissionOptionKind::DenyAlways]
                }
            };
            let pick = wanted
                .iter()
                .find_map(|k| p.permission.options.iter().find(|o| &o.kind == k));
            match pick {
                Some(o) => Decision::Answer(Resolution::Option(OptionResolution {
                    option_id: o.id.clone(),
                    note: None,
                })),
                None if policy == PermissionPolicy::Deny => {
                    Decision::Answer(Resolution::Declined(DeclinedResolution {
                        note: Some("denied by agentcode run --permission deny".to_owned()),
                    }))
                }
                None => Decision::Stop(format!(
                    "the agent asked for permission ({title}) but offered no way to allow it"
                )),
            }
        }
        RequestBody::Question(q) => match question {
            None => {
                let text = q
                    .question
                    .questions
                    .first()
                    .map_or("a question", |q| q.text.as_str());
                Decision::Stop(format!(
                    "the agent asked: {text}. Rerun with `--question decline` or \
                     `--question first` to answer questions."
                ))
            }
            Some(QuestionPolicy::Decline) => {
                Decision::Answer(Resolution::Declined(DeclinedResolution::default()))
            }
            Some(QuestionPolicy::First) => {
                let answers: BTreeMap<String, Answer> = q
                    .question
                    .questions
                    .iter()
                    .map(|q| {
                        let first = q.options.as_ref().and_then(|o| o.first());
                        let answer = match first {
                            Some(o) => Answer {
                                option_ids: vec![o.id.clone()],
                                text: None,
                            },
                            None => Answer {
                                option_ids: Vec::new(),
                                text: Some(String::new()),
                            },
                        };
                        (q.id.clone(), answer)
                    })
                    .collect();
                Decision::Answer(Resolution::Answers(AnswersResolution { answers }))
            }
        },
        RequestBody::Unknown(u) => Decision::Stop(format!(
            "the agent opened a request of a kind this program does not know ({})",
            u.tag
        )),
    }
}
