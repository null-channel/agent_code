//! Session configuration: the options the native driver offers, their
//! effects, and the capabilities it declares.
//!
//! Options (in `capabilities.config`):
//!
//! - `model` (`select`): any listed `provider/model` id from the configured
//!   providers, plus the session's current model. Takes effect on the next
//!   turn (`next_turn`).
//! - `effort` (`select`): `low`, `medium`, `high`, `xhigh`, `max`. Next turn.
//!
//! `permission_mode` takes `ask`, `accept_edits`, `plan` or `full_access`
//! and applies immediately, to the next permission check. `auto` is not
//! offered: the native loop has no classifier of its own.

use ac_llm::Effort;
use ac_protocol::model::{
    Capabilities, ConfigChoice, ConfigEffect, ConfigOption, ConfigOptionKind, ConfigValue,
    CostDetail, PermissionMode, Reasoning, Rewind, SystemPrompt, UsageDetail,
};

use crate::settings::NativeSettings;
use crate::toolset::QUESTION;

/// The efforts offered, low to high.
pub const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

/// The permission modes the loop enforces.
pub fn permission_modes() -> Vec<PermissionMode> {
    vec![
        PermissionMode::Ask,
        PermissionMode::AcceptEdits,
        PermissionMode::Plan,
        PermissionMode::FullAccess,
    ]
}

/// Parses an effort name.
pub fn parse_effort(s: &str) -> Result<Effort, String> {
    Ok(match s {
        "low" => Effort::Low,
        "medium" => Effort::Medium,
        "high" => Effort::High,
        "xhigh" => Effort::Xhigh,
        "max" => Effort::Max,
        other => {
            return Err(format!(
                "effort `{other}` is not one of {}",
                EFFORTS.join(", ")
            ));
        }
    })
}

/// Checks that a permission mode is one the loop enforces.
pub fn check_mode(m: &PermissionMode) -> Result<(), String> {
    if permission_modes().contains(m) {
        Ok(())
    } else {
        Err(format!(
            "permission mode `{m}` is not supported by the native agent (use ask, accept_edits, \
             plan or full_access)"
        ))
    }
}

/// How strict a mode is; higher is stricter.
fn strictness(m: &PermissionMode) -> u8 {
    match m {
        PermissionMode::FullAccess => 0,
        PermissionMode::AcceptEdits => 1,
        PermissionMode::Plan => 3,
        _ => 2,
    }
}

/// The stricter of two modes (for subagents).
pub fn stricter(a: &PermissionMode, b: &PermissionMode) -> PermissionMode {
    if strictness(b) > strictness(a) {
        b.clone()
    } else {
        a.clone()
    }
}

/// What a config change does, per key.
pub fn effect_of(key: &str) -> ConfigEffect {
    match key {
        "permission_mode" => ConfigEffect::Immediate,
        _ => ConfigEffect::NextTurn,
    }
}

/// The config options for a session whose model list is `models`.
pub fn options(models: &[String], current_model: &str) -> Vec<ConfigOption> {
    vec![
        model_option(models, Some(current_model)),
        ConfigOption {
            key: "effort".to_owned(),
            label: "Effort".to_owned(),
            description: Some(
                "How hard the model thinks. Providers map it to their own scale; applies from \
                 the next turn."
                    .into(),
            ),
            kind: ConfigOptionKind::Select,
            choices: EFFORTS
                .iter()
                .map(|e| ConfigChoice {
                    value: ConfigValue::String((*e).to_owned()),
                    label: (*e).to_owned(),
                    description: None,
                })
                .collect(),
            default: None,
        },
    ]
}

/// Before session creation, a server may support inference without
/// discovery. Advertise IDs through ProbeReport.models and permit a
/// manually supplied provider/model instead of inventing a default.
pub fn prompt_model() -> ConfigOption {
    ConfigOption {
        key: "model".into(),
        label: "Model".into(),
        description: Some("Choose a model or enter provider/model.".into()),
        kind: ConfigOptionKind::Text,
        choices: Vec::new(),
        default: None,
    }
}

fn model_option(models: &[String], current_model: Option<&str>) -> ConfigOption {
    let mut ids = models.to_vec();
    if let Some(current) = current_model
        && !ids.iter().any(|m| m == current)
    {
        ids.insert(0, current.to_owned());
    }
    ConfigOption {
        key: "model".to_owned(),
        label: "Model".to_owned(),
        description: Some("The model, as provider/model. Applies from the next turn.".into()),
        kind: ConfigOptionKind::Select,
        choices: ids
            .into_iter()
            .map(|id| ConfigChoice {
                value: ConfigValue::String(id.clone()),
                label: id,
                description: None,
            })
            .collect(),
        default: current_model.map(ConfigValue::from),
    }
}

/// The capabilities of an agent restricted to one provider.
pub(crate) fn scoped_capabilities(
    models: &[String],
    current_model: Option<&str>,
    settings: &NativeSettings,
) -> Capabilities {
    let mut caps = capabilities(vec![model_option(models, current_model)], false);
    caps.images = false;
    caps.questions = settings.allows_builtin(QUESTION);
    caps.plan = settings.allows_builtin("todo");
    caps
}

/// The capabilities of a native session.
pub fn capabilities(config: Vec<ConfigOption>, subagents: bool) -> Capabilities {
    Capabilities {
        resume: true,
        steer: true,
        fork: true,
        rewind: Rewind::Conversation,
        images: true,
        reasoning: Reasoning::Summary,
        plan: true,
        questions: true,
        subagents,
        usage: UsageDetail::PerModel,
        cost: CostDetail::PerTurn,
        rate_limits: false,
        mcp_passthrough: true,
        system_prompt: SystemPrompt::Replace,
        permission_modes: permission_modes(),
        config,
        commands: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn efforts_and_modes() {
        assert_eq!(parse_effort("xhigh"), Ok(Effort::Xhigh));
        assert!(parse_effort("ultra").is_err());
        assert!(check_mode(&PermissionMode::Auto).is_err());
        assert!(check_mode(&PermissionMode::Plan).is_ok());
        assert_eq!(
            stricter(&PermissionMode::FullAccess, &PermissionMode::Plan),
            PermissionMode::Plan
        );
        assert_eq!(
            stricter(&PermissionMode::Ask, &PermissionMode::AcceptEdits),
            PermissionMode::Ask
        );
    }

    #[test]
    fn current_model_is_always_a_choice() {
        let o = options(&["a/x".into()], "b/y");
        assert_eq!(o[0].choices.len(), 2);
        assert_eq!(o[0].choices[0].value, ConfigValue::String("b/y".into()));
    }
}
