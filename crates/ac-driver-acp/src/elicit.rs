//! Form elicitation (`elicitation/create` in form mode) as a question
//! request, and answers back into the form's content.
//!
//! Each schema property becomes one question keyed by the property name:
//! a string with `enum`/`oneOf` values or a boolean becomes a single choice,
//! a multi-select array becomes a multiple choice, and other strings,
//! numbers and integers are free text (numbers are parsed when answered).
//! The elicitation's message heads the first question. A form without
//! properties becomes one confirmation question.

use std::collections::BTreeMap;

use ac_protocol::model::{Answer, Question, QuestionOption};
use agent_client_protocol::v1::schema as acp;
use serde_json::{Map, Value};

/// The id of the confirmation question of a form without fields.
const CONFIRM: &str = "confirm";

#[derive(Debug, Clone, PartialEq)]
enum FieldKind {
    Text,
    Number,
    Integer,
    Bool,
    Single,
    Multi,
}

#[derive(Debug, Clone, PartialEq)]
struct Field {
    key: String,
    kind: FieldKind,
}

/// A form being asked, kept to turn answers into content.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Form {
    fields: Vec<Field>,
}

fn option(id: &str, label: &str, description: Option<String>) -> QuestionOption {
    QuestionOption {
        id: id.to_owned(),
        label: label.to_owned(),
        description,
    }
}

fn question(id: &str, header: Option<String>, text: String) -> Question {
    Question {
        id: id.to_owned(),
        header,
        text,
        options: None,
        multi: false,
        allow_other: false,
        secret: false,
    }
}

impl Form {
    /// The questions for a form schema.
    pub fn from_schema(schema: &acp::ElicitationSchema, message: &str) -> (Self, Vec<Question>) {
        let mut fields = Vec::new();
        let mut questions = Vec::new();
        for (key, prop) in &schema.properties {
            let (title, description, kind, options) = match prop {
                acp::ElicitationPropertySchema::String(s) => {
                    let options: Option<Vec<QuestionOption>> = match (&s.one_of, &s.enum_values) {
                        (Some(one_of), _) => Some(
                            one_of
                                .iter()
                                .map(|o| option(&o.value, &o.title, o.description.clone()))
                                .collect(),
                        ),
                        (None, Some(values)) => {
                            Some(values.iter().map(|v| option(v, v, None)).collect())
                        }
                        _ => None,
                    };
                    let kind = if options.is_some() {
                        FieldKind::Single
                    } else {
                        FieldKind::Text
                    };
                    (s.title.clone(), s.description.clone(), kind, options)
                }
                acp::ElicitationPropertySchema::Number(n) => (
                    n.title.clone(),
                    n.description.clone(),
                    FieldKind::Number,
                    None,
                ),
                acp::ElicitationPropertySchema::Integer(n) => (
                    n.title.clone(),
                    n.description.clone(),
                    FieldKind::Integer,
                    None,
                ),
                acp::ElicitationPropertySchema::Boolean(b) => (
                    b.title.clone(),
                    b.description.clone(),
                    FieldKind::Bool,
                    Some(vec![
                        option("true", "Yes", None),
                        option("false", "No", None),
                    ]),
                ),
                acp::ElicitationPropertySchema::Array(a) => {
                    let options = match &a.items {
                        acp::MultiSelectItems::String(s) => {
                            s.values.iter().map(|v| option(v, v, None)).collect()
                        }
                        acp::MultiSelectItems::Titled(t) => t
                            .options
                            .iter()
                            .map(|o| option(&o.value, &o.title, o.description.clone()))
                            .collect(),
                        _ => Vec::new(),
                    };
                    (
                        a.title.clone(),
                        a.description.clone(),
                        FieldKind::Multi,
                        Some(options),
                    )
                }
                _ => (None, None, FieldKind::Text, None),
            };
            let text = description
                .clone()
                .or_else(|| title.clone())
                .unwrap_or_else(|| key.clone());
            let mut q = question(key, title, text);
            q.multi = kind == FieldKind::Multi;
            q.options = options;
            questions.push(q);
            fields.push(Field {
                key: key.clone(),
                kind,
            });
        }
        if questions.is_empty() {
            let mut q = question(CONFIRM, None, message.to_owned());
            q.options = Some(vec![option("accept", "Continue", None)]);
            questions.push(q);
        } else if let Some(first) = questions.first_mut()
            && !message.is_empty()
        {
            first.text = format!("{message}\n\n{}", first.text);
        }
        (Self { fields }, questions)
    }

    /// The content for the answers, or why they do not fit the form.
    pub fn answer(&self, answers: &BTreeMap<String, Answer>) -> Result<Map<String, Value>, String> {
        let mut out = Map::new();
        for f in &self.fields {
            let Some(a) = answers.get(&f.key) else {
                continue;
            };
            let text = a.text.as_deref().map(str::trim);
            let value = match f.kind {
                FieldKind::Multi => Value::from(a.option_ids.clone()),
                FieldKind::Single => match (a.option_ids.first(), text) {
                    (Some(id), _) => Value::from(id.clone()),
                    (None, Some(t)) => Value::from(t.to_owned()),
                    (None, None) => continue,
                },
                FieldKind::Bool => match a.option_ids.first().map(String::as_str).or(text) {
                    Some("true" | "yes" | "Yes") => Value::Bool(true),
                    Some("false" | "no" | "No") => Value::Bool(false),
                    Some(other) => {
                        return Err(format!("`{}` takes yes or no, not `{other}`", f.key));
                    }
                    None => continue,
                },
                FieldKind::Text => match text.or(a.option_ids.first().map(String::as_str)) {
                    Some(t) => Value::from(t.to_owned()),
                    None => continue,
                },
                FieldKind::Number => match text {
                    Some(t) => match t.parse::<f64>() {
                        Ok(n) if n.is_finite() => Value::from(n),
                        _ => return Err(format!("`{}` takes a number, not `{t}`", f.key)),
                    },
                    None => continue,
                },
                FieldKind::Integer => match text {
                    Some(t) => match t.parse::<i64>() {
                        Ok(n) => Value::from(n),
                        Err(_) => {
                            return Err(format!("`{}` takes a whole number, not `{t}`", f.key));
                        }
                    },
                    None => continue,
                },
            };
            out.insert(f.key.clone(), value);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn schema(v: Value) -> acp::ElicitationSchema {
        serde_json::from_value(v).unwrap()
    }

    fn ans(ids: &[&str], text: Option<&str>) -> Answer {
        Answer {
            option_ids: ids.iter().map(|s| (*s).to_owned()).collect(),
            text: text.map(str::to_owned),
        }
    }

    #[test]
    fn maps_every_property_kind() {
        let s = schema(json!({
            "type": "object",
            "properties": {
                "branch": {"type": "string", "title": "Branch", "enum": ["main", "dev"]},
                "count": {"type": "integer"},
                "ok": {"type": "boolean", "description": "Proceed?"},
                "tags": {"type": "array", "items": {"type": "string", "enum": ["a", "b"]}},
                "why": {"type": "string"}
            }
        }));
        let (form, qs) = Form::from_schema(&s, "Pick");
        assert_eq!(qs.len(), 5);
        let branch = qs.iter().find(|q| q.id == "branch").unwrap();
        assert_eq!(branch.header.as_deref(), Some("Branch"));
        assert_eq!(branch.options.as_ref().unwrap().len(), 2);
        assert!(qs.iter().find(|q| q.id == "tags").unwrap().multi);
        assert!(qs[0].text.starts_with("Pick\n\n"));
        let answers: BTreeMap<String, Answer> = [
            ("branch".to_owned(), ans(&["dev"], None)),
            ("count".to_owned(), ans(&[], Some("3"))),
            ("ok".to_owned(), ans(&["true"], None)),
            ("tags".to_owned(), ans(&["a", "b"], None)),
        ]
        .into_iter()
        .collect();
        let content = form.answer(&answers).unwrap();
        assert_eq!(
            Value::Object(content),
            json!({"branch": "dev", "count": 3, "ok": true, "tags": ["a", "b"]})
        );
        let bad: BTreeMap<String, Answer> = [("count".to_owned(), ans(&[], Some("x")))]
            .into_iter()
            .collect();
        assert!(form.answer(&bad).is_err());
    }

    #[test]
    fn an_empty_form_is_a_confirmation() {
        let (form, qs) = Form::from_schema(
            &schema(json!({"type": "object", "properties": {}})),
            "Go on?",
        );
        assert_eq!(qs.len(), 1);
        assert_eq!(qs[0].text, "Go on?");
        assert!(form.answer(&BTreeMap::new()).unwrap().is_empty());
    }
}
