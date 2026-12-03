//! Approvals and questions: Codex server requests to requests, and
//! resolutions back to Codex responses.
//!
//! | Codex request                           | Ours        | Options / answers |
//! |-----------------------------------------|-------------|-------------------|
//! | `item/commandExecution/requestApproval` | permission  | `accept` (allow once), `accept_session`, `accept_always` (the proposed exec-policy rule), `network-N` (a proposed host rule), `decline` (deny), `cancel` (deny and stop the turn) |
//! | `item/fileChange/requestApproval`       | permission  | `accept`, `accept_session`, `decline`, `cancel` |
//! | `item/permissions/requestApproval`      | permission  | `turn` (grant for this turn), `session`, `deny` |
//! | `item/tool/requestUserInput`            | question    | one question each; option ids are indexes, answered with labels |
//! | `mcpServer/elicitation/request` (form)  | question    | one question per form field |
//! | `mcpServer/elicitation/request` (url)   | permission  | `accept` (done), `decline` |
//!
//! A `declined` resolution (and any resolution type this version does not
//! know) is `decline` for approvals, an empty grant for permissions, no
//! answers for questions and `decline` for elicitations.

mod elicitation;

use ac_protocol::driver::DriverError;
use ac_protocol::model::{
    PermissionOption, PermissionOptionKind, PermissionPrompt, PermissionRequest, Question,
    QuestionOption, QuestionPrompt, QuestionRequest, RequestBody, Resolution,
};
use serde_json::{Map, Value, json};

use crate::wire::server::{
    CommandApprovalParams, FileChangeApprovalParams, NetworkPolicyAmendment,
    PermissionsApprovalParams, ServerRequest, UserInputParams,
};
pub use elicitation::FormField;

/// What the driver remembers about an open request to answer it.
#[derive(Debug, Clone, PartialEq)]
pub enum Answerer {
    /// A command approval.
    Command {
        /// The proposed exec-policy rule.
        amendment: Option<Vec<String>>,
        /// The proposed host rules.
        network: Vec<NetworkPolicyAmendment>,
        /// Only one-time decisions are valid (`humanCommand`).
        one_time_only: bool,
    },
    /// A file change approval.
    FileChange,
    /// A permissions request; the profile asked for.
    Permissions(Value),
    /// A `request_user_input` question set: per question, its option
    /// labels.
    UserInput(Vec<(String, Vec<String>)>),
    /// A form elicitation.
    Form(Vec<FormField>),
    /// A URL elicitation.
    Url,
}

fn opt(id: &str, label: &str, kind: PermissionOptionKind) -> PermissionOption {
    PermissionOption {
        id: id.to_owned(),
        label: label.to_owned(),
        kind,
    }
}

fn permission(
    title: String,
    description: Option<String>,
    options: Vec<PermissionOption>,
) -> RequestBody {
    RequestBody::Permission(PermissionRequest {
        permission: PermissionPrompt {
            title,
            description,
            options,
        },
    })
}

/// The request to open for a server request, with what is needed to answer
/// it. `None` for server requests that are not approvals or questions.
/// `file_title` names the files of the item a file change approval is
/// about, when known.
pub fn open(req: &ServerRequest, file_title: Option<String>) -> Option<(RequestBody, Answerer)> {
    Some(match req {
        ServerRequest::CommandApproval(p) => command(p),
        ServerRequest::FileChangeApproval(p) => file_change(p, file_title),
        ServerRequest::PermissionsApproval(p) => permissions(p),
        ServerRequest::UserInput(p) => user_input(p),
        ServerRequest::Elicitation(p) => elicitation::open(p),
        ServerRequest::Other(_) => return None,
    })
}

fn command(p: &CommandApprovalParams) -> (RequestBody, Answerer) {
    use PermissionOptionKind as K;
    let one_time_only = p.kind.as_deref() == Some("humanCommand");
    let cmd = p.command.clone().unwrap_or_default();
    let title = match (&p.network_approval_context, p.kind.as_deref()) {
        (Some(n), _) => format!("Allow network access to {}", n.host),
        (None, Some("writeStdin")) => format!("Send input to `{cmd}`"),
        _ => format!("Run `{cmd}`"),
    };
    let mut description: Vec<String> = Vec::new();
    if let Some(r) = &p.reason {
        description.push(r.clone());
    }
    if let Some(cwd) = &p.cwd {
        description.push(format!("In {cwd}"));
    }
    let mut options = vec![opt("accept", "Allow once", K::AllowOnce)];
    let amendment = if one_time_only {
        None
    } else {
        p.proposed_execpolicy_amendment
            .clone()
            .filter(|a| !a.is_empty())
    };
    let network = if one_time_only {
        Vec::new()
    } else {
        p.proposed_network_policy_amendments
            .clone()
            .unwrap_or_default()
    };
    if !one_time_only {
        options.push(opt(
            "accept_session",
            "Allow for this session",
            K::AllowSession,
        ));
    }
    if let Some(a) = &amendment {
        let label = format!("Always allow commands starting with `{}`", a.join(" "));
        options.push(opt("accept_always", &label, K::AllowAlways));
    }
    for (i, n) in network.iter().enumerate() {
        let (label, kind) = if n.action == "deny" {
            (format!("Always deny {}", n.host), K::DenyAlways)
        } else {
            (format!("Always allow {}", n.host), K::AllowAlways)
        };
        options.push(opt(&format!("network-{i}"), &label, kind));
    }
    options.push(opt("decline", "Deny", K::Deny));
    options.push(opt("cancel", "Deny and stop", K::Deny));
    let description = (!description.is_empty()).then(|| description.join("\n"));
    (
        permission(title, description, options),
        Answerer::Command {
            amendment,
            network,
            one_time_only,
        },
    )
}

fn file_change(p: &FileChangeApprovalParams, files: Option<String>) -> (RequestBody, Answerer) {
    use PermissionOptionKind as K;
    let title = files.unwrap_or_else(|| "Apply file changes".to_owned());
    let mut description: Vec<String> = Vec::new();
    if let Some(r) = &p.reason {
        description.push(r.clone());
    }
    if let Some(root) = &p.grant_root {
        description.push(format!(
            "Asks to write under {root} for the rest of the session"
        ));
    }
    let options = vec![
        opt("accept", "Allow once", K::AllowOnce),
        opt(
            "accept_session",
            "Allow these files for this session",
            K::AllowSession,
        ),
        opt("decline", "Deny", K::Deny),
        opt("cancel", "Deny and stop", K::Deny),
    ];
    let description = (!description.is_empty()).then(|| description.join("\n"));
    (
        permission(title, description, options),
        Answerer::FileChange,
    )
}

fn permissions(p: &PermissionsApprovalParams) -> (RequestBody, Answerer) {
    use PermissionOptionKind as K;
    let mut what: Vec<String> = Vec::new();
    if p.permissions
        .pointer("/network/enabled")
        .and_then(Value::as_bool)
        == Some(true)
    {
        what.push("network access".into());
    }
    for (key, label) in [("write", "write"), ("read", "read")] {
        if let Some(paths) = p
            .permissions
            .pointer(&format!("/fileSystem/{key}"))
            .and_then(Value::as_array)
        {
            let paths: Vec<&str> = paths.iter().filter_map(Value::as_str).collect();
            if !paths.is_empty() {
                what.push(format!("{label} access to {}", paths.join(", ")));
            }
        }
    }
    let title = if what.is_empty() {
        "Grant extra permissions".to_owned()
    } else {
        format!("Grant {}", what.join("; "))
    };
    let options = vec![
        opt("turn", "Allow for this turn", K::AllowOnce),
        opt("session", "Allow for this session", K::AllowSession),
        opt("deny", "Deny", K::Deny),
    ];
    (
        permission(title, p.reason.clone(), options),
        Answerer::Permissions(p.permissions.clone()),
    )
}

fn user_input(p: &UserInputParams) -> (RequestBody, Answerer) {
    let mut keep = Vec::new();
    let questions = p
        .questions
        .iter()
        .map(|q| {
            let labels: Vec<String> = q
                .options
                .iter()
                .flatten()
                .map(|o| o.label.clone())
                .collect();
            keep.push((q.id.clone(), labels));
            Question {
                id: q.id.clone(),
                header: (!q.header.is_empty()).then(|| q.header.clone()),
                text: q.question.clone(),
                options: q.options.as_ref().map(|opts| {
                    opts.iter()
                        .enumerate()
                        .map(|(i, o)| QuestionOption {
                            id: i.to_string(),
                            label: o.label.clone(),
                            description: (!o.description.is_empty()).then(|| o.description.clone()),
                        })
                        .collect()
                }),
                multi: false,
                allow_other: q.is_other,
                secret: q.is_secret,
            }
        })
        .collect();
    (
        RequestBody::Question(QuestionRequest {
            question: QuestionPrompt { questions },
        }),
        Answerer::UserInput(keep),
    )
}

fn invalid(message: impl Into<String>) -> DriverError {
    DriverError::InvalidParams {
        message: message.into(),
    }
}

/// The Codex response for a resolution. `InvalidParams` when the
/// resolution does not fit the request.
pub fn answer(a: &Answerer, r: &Resolution) -> Result<Value, DriverError> {
    let option = match r {
        Resolution::Option(o) => Some(o.option_id.as_str()),
        Resolution::Answers(_) => None,
        // Declined, or a resolution type this version does not know.
        _ => return Ok(decline(a)),
    };
    match (a, option) {
        (
            Answerer::Command {
                amendment,
                network,
                one_time_only,
            },
            Some(id),
        ) => {
            let decision = match id {
                "accept" => json!("accept"),
                "accept_session" if !one_time_only => json!("acceptForSession"),
                "accept_always" if amendment.is_some() => json!({
                    "acceptWithExecpolicyAmendment": {"execpolicy_amendment": amendment}
                }),
                "decline" => json!("decline"),
                "cancel" => json!("cancel"),
                other => match other
                    .strip_prefix("network-")
                    .and_then(|i| i.parse::<usize>().ok())
                    .and_then(|i| network.get(i))
                {
                    Some(n) => json!({
                        "applyNetworkPolicyAmendment": {"network_policy_amendment": n}
                    }),
                    None => return Err(invalid(format!("unknown option `{other}`"))),
                },
            };
            Ok(json!({ "decision": decision }))
        }
        (Answerer::FileChange, Some(id)) => {
            let decision = match id {
                "accept" => "accept",
                "accept_session" => "acceptForSession",
                "decline" => "decline",
                "cancel" => "cancel",
                other => return Err(invalid(format!("unknown option `{other}`"))),
            };
            Ok(json!({ "decision": decision }))
        }
        (Answerer::Permissions(asked), Some(id)) => match id {
            "turn" => Ok(json!({"permissions": asked, "scope": "turn"})),
            "session" => Ok(json!({"permissions": asked, "scope": "session"})),
            "deny" => Ok(decline(a)),
            other => Err(invalid(format!("unknown option `{other}`"))),
        },
        (Answerer::Url, Some(id)) => match id {
            "accept" => Ok(json!({"action": "accept", "content": null})),
            "decline" => Ok(decline(a)),
            other => Err(invalid(format!("unknown option `{other}`"))),
        },
        (Answerer::UserInput(questions), None) => {
            let Resolution::Answers(ans) = r else {
                return Ok(decline(a));
            };
            let mut out = Map::new();
            for (qid, given) in &ans.answers {
                let Some((_, labels)) = questions.iter().find(|(id, _)| id == qid) else {
                    return Err(invalid(format!("unknown question `{qid}`")));
                };
                let mut list = Vec::new();
                for o in &given.option_ids {
                    let label = o
                        .parse::<usize>()
                        .ok()
                        .and_then(|i| labels.get(i))
                        .ok_or_else(|| invalid(format!("unknown option `{o}` for `{qid}`")))?;
                    list.push(Value::String(label.clone()));
                }
                if let Some(t) = &given.text {
                    list.push(Value::String(t.clone()));
                }
                out.insert(qid.clone(), json!({ "answers": list }));
            }
            Ok(json!({ "answers": out }))
        }
        (Answerer::Form(fields), None) => {
            let Resolution::Answers(ans) = r else {
                return Ok(decline(a));
            };
            elicitation::answer(fields, ans)
        }
        (Answerer::UserInput(_) | Answerer::Form(_), Some(_)) => Err(invalid(
            "a question is answered with `answers`, not an option",
        )),
        (_, None) => Err(invalid("a permission request is answered with an option")),
    }
}

/// The response for a dismissed request.
pub fn decline(a: &Answerer) -> Value {
    match a {
        Answerer::Command { .. } | Answerer::FileChange => json!({"decision": "decline"}),
        Answerer::Permissions(_) => json!({"permissions": {}, "scope": "turn"}),
        Answerer::UserInput(_) => json!({"answers": {}}),
        Answerer::Form(_) | Answerer::Url => json!({"action": "decline", "content": null}),
    }
}

#[cfg(test)]
mod tests;
