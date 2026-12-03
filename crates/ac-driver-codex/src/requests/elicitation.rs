//! MCP elicitations: a form becomes one question per field, a URL a
//! permission-style confirmation.

use ac_protocol::driver::DriverError;
use ac_protocol::model::{
    Answer, AnswersResolution, PermissionOption, PermissionOptionKind, PermissionPrompt,
    PermissionRequest, Question, QuestionOption, QuestionPrompt, QuestionRequest, RequestBody,
};
use serde_json::{Map, Value, json};

use super::Answerer;
use crate::wire::server::ElicitationParams;

/// The question id used for a form with no fields (a plain confirmation).
const CONFIRM: &str = "confirm";

/// One field of an elicitation form.
#[derive(Debug, Clone, PartialEq)]
pub struct FormField {
    /// The property name, also the question id.
    pub name: String,
    /// What value it takes.
    pub kind: FieldKind,
    /// Must be answered.
    pub required: bool,
}

/// What value a form field takes.
#[derive(Debug, Clone, PartialEq)]
pub enum FieldKind {
    /// Free text.
    Text,
    /// A number.
    Number,
    /// A whole number.
    Integer,
    /// Yes or no.
    Boolean,
    /// One of these values.
    Choice(Vec<String>),
    /// Several of these values.
    Choices(Vec<String>),
    /// Accept or decline a form with no fields.
    Confirm,
}

/// `(value, label)` pairs of an enum schema (`enum` + `enumNames`, or
/// `oneOf`/`anyOf` of `{const, title}`).
fn choices(s: &Value) -> Option<Vec<(String, String)>> {
    if let Some(values) = s.get("enum").and_then(Value::as_array) {
        let names = s.get("enumNames").and_then(Value::as_array);
        return Some(
            values
                .iter()
                .enumerate()
                .filter_map(|(i, v)| {
                    let v = v.as_str()?.to_owned();
                    let label = names
                        .and_then(|n| n.get(i))
                        .and_then(Value::as_str)
                        .map_or_else(|| v.clone(), str::to_owned);
                    Some((v, label))
                })
                .collect(),
        );
    }
    let list = s
        .get("oneOf")
        .or_else(|| s.get("anyOf"))
        .and_then(Value::as_array)?;
    Some(
        list.iter()
            .filter_map(|o| {
                let v = o.get("const")?.as_str()?.to_owned();
                let label = o
                    .get("title")
                    .and_then(Value::as_str)
                    .map_or_else(|| v.clone(), str::to_owned);
                Some((v, label))
            })
            .collect(),
    )
}

fn field(name: &str, s: &Value, required: bool) -> (FormField, Question) {
    let title = s.get("title").and_then(Value::as_str);
    let text = s
        .get("description")
        .and_then(Value::as_str)
        .or(title)
        .unwrap_or(name)
        .to_owned();
    let ty = s.get("type").and_then(Value::as_str).unwrap_or("string");
    let (kind, options, multi) = if ty == "boolean" {
        let opts = vec![
            ("true".to_owned(), "Yes".to_owned()),
            ("false".to_owned(), "No".to_owned()),
        ];
        (FieldKind::Boolean, Some(opts), false)
    } else if ty == "array" {
        let opts = s.get("items").and_then(choices).unwrap_or_default();
        let values = opts.iter().map(|(v, _)| v.clone()).collect();
        (FieldKind::Choices(values), Some(opts), true)
    } else if let Some(opts) = choices(s) {
        let values = opts.iter().map(|(v, _)| v.clone()).collect();
        (FieldKind::Choice(values), Some(opts), false)
    } else if ty == "number" {
        (FieldKind::Number, None, false)
    } else if ty == "integer" {
        (FieldKind::Integer, None, false)
    } else {
        (FieldKind::Text, None, false)
    };
    let question = Question {
        id: name.to_owned(),
        header: Some(title.unwrap_or(name).to_owned()),
        text,
        options: options.map(|o| {
            o.into_iter()
                .map(|(id, label)| QuestionOption {
                    id,
                    label,
                    description: None,
                })
                .collect()
        }),
        multi,
        allow_other: false,
        secret: false,
    };
    let f = FormField {
        name: name.to_owned(),
        kind,
        required,
    };
    (f, question)
}

/// The request for an elicitation.
pub(super) fn open(p: &ElicitationParams) -> (RequestBody, Answerer) {
    if p.mode == "url" {
        let url = p.url.clone().unwrap_or_default();
        let options = vec![
            PermissionOption {
                id: "accept".into(),
                label: "Done".into(),
                kind: PermissionOptionKind::AllowOnce,
            },
            PermissionOption {
                id: "decline".into(),
                label: "Decline".into(),
                kind: PermissionOptionKind::Deny,
            },
        ];
        let body = RequestBody::Permission(PermissionRequest {
            permission: PermissionPrompt {
                title: format!("{} asks you to open {url}", p.server_name),
                description: (!p.message.is_empty()).then(|| p.message.clone()),
                options,
            },
        });
        return (body, Answerer::Url);
    }
    let schema = p.requested_schema.clone().unwrap_or(Value::Null);
    let required: Vec<&str> = schema
        .get("required")
        .and_then(Value::as_array)
        .map(|r| r.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let mut fields = Vec::new();
    let mut questions = Vec::new();
    if let Some(props) = schema.get("properties").and_then(Value::as_object) {
        for (name, s) in props {
            let (f, q) = field(name, s, required.contains(&name.as_str()));
            fields.push(f);
            questions.push(q);
        }
    }
    if questions.is_empty() {
        fields.push(FormField {
            name: CONFIRM.into(),
            kind: FieldKind::Confirm,
            required: true,
        });
        questions.push(Question {
            id: CONFIRM.into(),
            header: None,
            text: String::new(),
            options: Some(vec![QuestionOption {
                id: "accept".into(),
                label: "Accept".into(),
                description: None,
            }]),
            multi: false,
            allow_other: false,
            secret: false,
        });
    }
    // The form's message leads the first question.
    let lead = format!("{} asks: {}", p.server_name, p.message);
    if let Some(first) = questions.first_mut() {
        first.text = if first.text.is_empty() {
            lead
        } else {
            format!("{lead}\n\n{}", first.text)
        };
    }
    let body = RequestBody::Question(QuestionRequest {
        question: QuestionPrompt { questions },
    });
    (body, Answerer::Form(fields))
}

fn invalid(message: String) -> DriverError {
    DriverError::InvalidParams { message }
}

fn value(f: &FormField, a: &Answer) -> Result<Option<Value>, DriverError> {
    let first = a.option_ids.first().map(String::as_str);
    let text = a.text.as_deref();
    let bad = |what: &str| invalid(format!("`{}`: {what}", f.name));
    Ok(match &f.kind {
        FieldKind::Confirm => None,
        FieldKind::Text => text.map(|t| json!(t)),
        FieldKind::Number => match text {
            Some(t) => Some(json!(
                t.trim().parse::<f64>().map_err(|_| bad("not a number"))?
            )),
            None => None,
        },
        FieldKind::Integer => match text {
            Some(t) => Some(json!(
                t.trim()
                    .parse::<i64>()
                    .map_err(|_| bad("not a whole number"))?
            )),
            None => None,
        },
        FieldKind::Boolean => match first {
            Some("true") => Some(json!(true)),
            Some("false") => Some(json!(false)),
            Some(_) => return Err(bad("expected `true` or `false`")),
            None => None,
        },
        FieldKind::Choice(values) => match first {
            Some(v) if values.iter().any(|x| x == v) => Some(json!(v)),
            Some(_) => return Err(bad("unknown option")),
            None => None,
        },
        FieldKind::Choices(values) => {
            if a.option_ids.iter().any(|o| !values.contains(o)) {
                return Err(bad("unknown option"));
            }
            Some(json!(a.option_ids))
        }
    })
}

/// The response for answers to a form.
pub(super) fn answer(fields: &[FormField], ans: &AnswersResolution) -> Result<Value, DriverError> {
    if let Some(unknown) = ans
        .answers
        .keys()
        .find(|k| !fields.iter().any(|f| &f.name == *k))
    {
        return Err(invalid(format!("unknown question `{unknown}`")));
    }
    if fields.iter().any(|f| f.kind == FieldKind::Confirm) {
        let accepted = ans
            .answers
            .get(CONFIRM)
            .is_some_and(|a| a.option_ids.iter().any(|o| o == "accept"));
        return Ok(if accepted {
            json!({"action": "accept", "content": {}})
        } else {
            json!({"action": "decline", "content": null})
        });
    }
    let mut content = Map::new();
    let mut incomplete = false;
    for f in fields {
        let v = match ans.answers.get(&f.name) {
            Some(a) => value(f, a)?,
            None => None,
        };
        match v {
            Some(v) => {
                content.insert(f.name.clone(), v);
            }
            None => incomplete |= f.required,
        }
    }
    if incomplete {
        // A required field left out: the person did not complete the form.
        return Ok(json!({"action": "decline", "content": null}));
    }
    Ok(json!({"action": "accept", "content": content}))
}
