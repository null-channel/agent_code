//! An asynchronous question arrives as an agent message, with no server
//! request to reply to. Keep the text for history and open a linked question
//! for the lifetime of the turn. A dismissal simply closes the card.

use ac_driver_api::EmitError;
use ac_protocol::driver::{DriverError, DriverRequest};
use ac_protocol::model::{
    Liveness, Question, QuestionOption, QuestionPrompt, QuestionRequest, RequestBody, Resolution,
};
use serde_json::json;

use super::{Shared, State};
use crate::wire::items::ThreadItem;

pub(super) async fn open(
    shared: &Shared,
    st: &mut State,
    item_id: &str,
    item: &ThreadItem,
) -> Result<(), EmitError> {
    let ThreadItem::AgentMessage { questions, .. } = item else {
        return Ok(());
    };
    // Either notification can carry the questions. Even after an immediate
    // answer, the matching item/completed must not reopen the card.
    let id = format!("async-{item_id}");
    if questions.is_empty() || !st.used_requests.insert(id.clone()) {
        return Ok(());
    }
    let prompt = QuestionPrompt {
        questions: questions
            .iter()
            .enumerate()
            .map(|(index, q)| Question {
                id: index.to_string(),
                header: None,
                text: q.title.clone(),
                options: q.options.as_ref().map(|choices| {
                    choices
                        .iter()
                        .enumerate()
                        .map(|(i, label)| QuestionOption {
                            id: i.to_string(),
                            label: label.clone(),
                            description: None,
                        })
                        .collect()
                }),
                multi: false,
                allow_other: true,
                secret: false,
            })
            .collect(),
    };
    shared
        .emitter
        .request_opened(DriverRequest {
            id: id.clone(),
            item_id: Some(item_id.to_owned()),
            // CONTRACT: use the open enum's live fallback until the protocol
            // names questions that remain answerable while work continues.
            liveness: Liveness::parse("live_async"),
            body: RequestBody::Question(QuestionRequest {
                question: prompt.clone(),
            }),
        })
        .await?;
    st.async_questions.insert(id, prompt);
    Ok(())
}

/// Send only answered questions, in display order. Quote each pair as data
/// so a multiline label cannot look like a separate user message.
pub(super) fn reply(
    prompt: &QuestionPrompt,
    resolution: &Resolution,
) -> Result<Option<String>, DriverError> {
    let invalid = |message: &str| DriverError::InvalidParams {
        message: message.to_owned(),
    };
    let answers = match resolution {
        Resolution::Declined(_) => return Ok(None),
        Resolution::Answers(a) => &a.answers,
        _ => return Err(invalid("expected answers or a dismissal")),
    };
    let mut pairs = Vec::new();
    for q in &prompt.questions {
        let Some(a) = answers.get(&q.id) else {
            continue;
        };
        let value = match (a.option_ids.as_slice(), a.text.as_deref()) {
            ([id], None) => q
                .options
                .iter()
                .flatten()
                .find(|o| &o.id == id)
                .map(|o| o.label.as_str())
                .ok_or_else(|| invalid("unknown question option"))?,
            ([], Some(text)) => text,
            _ => return Err(invalid("choose one option or enter an answer")),
        };
        pairs.push(json!({"question": q.text, "answer": value}));
    }
    if pairs.len() != answers.len() {
        return Err(invalid("unknown question"));
    }
    Ok((!pairs.is_empty()).then(|| format!("My answers to your questions:\n{}", json!(pairs))))
}
