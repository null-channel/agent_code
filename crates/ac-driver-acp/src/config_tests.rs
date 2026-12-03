use ac_protocol::model::{ConfigValue, PermissionMode};
use serde_json::{Value, json};

use super::*;

fn options(v: Value) -> Vec<acp::SessionConfigOption> {
    serde_json::from_value(v).unwrap()
}

fn sample() -> ConfigModel {
    let mut m = ConfigModel::new(None);
    m.load(
        Some(&options(json!([
            {"id": "m", "name": "Model", "category": "model", "type": "select", "currentValue": "fast",
             "options": [{"value": "fast", "name": "Fast"}, {"value": "smart", "name": "Smart"}]},
            {"id": "think", "name": "Thinking", "category": "thought_level", "type": "select", "currentValue": "low",
             "options": [{"group": "g", "name": "G", "options": [{"value": "low", "name": "Low"}, {"value": "high", "name": "High"}]}]},
            {"id": "mode", "name": "Mode", "category": "mode", "type": "select", "currentValue": "default",
             "options": [{"value": "default", "name": "Default"}, {"value": "plan", "name": "Plan"}, {"value": "custom", "name": "Custom"}]},
            {"id": "model", "name": "Shadow", "type": "boolean", "currentValue": true},
            {"id": "verbose", "name": "Verbose", "type": "boolean", "currentValue": false}
        ]))),
        None,
    );
    m
}

#[test]
fn maps_categories_to_shared_keys() {
    let m = sample();
    let keys: Vec<String> = m.config_options().into_iter().map(|o| o.key).collect();
    assert_eq!(
        keys,
        vec!["model", "effort", "mode", "option.model", "verbose"]
    );
    let c = m.session_config();
    assert_eq!(c.model.as_deref(), Some("fast"));
    assert_eq!(c.effort.as_deref(), Some("low"));
    assert_eq!(c.permission_mode, Some(PermissionMode::Ask));
    assert_eq!(
        c.options.get("mode"),
        Some(&ConfigValue::String("default".into()))
    );
    assert_eq!(c.options.get("verbose"), Some(&ConfigValue::Bool(false)));
    assert_eq!(
        m.permission_modes(),
        vec![PermissionMode::Ask, PermissionMode::Plan]
    );
}

#[test]
fn resolves_sets_and_refuses_what_is_not_offered() {
    let m = sample();
    assert_eq!(
        m.resolve_set("model", &"smart".into()).unwrap(),
        SetPlan::Option {
            config_id: "m".into(),
            value: OptValue::Select("smart".into())
        }
    );
    assert_eq!(
        m.resolve_set("permission_mode", &"plan".into()).unwrap(),
        SetPlan::Option {
            config_id: "mode".into(),
            value: OptValue::Select("plan".into())
        }
    );
    let unsupported = |r: Result<SetPlan, DriverError>, cap: &str| {
        assert!(matches!(r, Err(DriverError::Unsupported { capability }) if capability == cap));
    };
    unsupported(
        m.resolve_set("permission_mode", &"full_access".into()),
        "permission_mode",
    );
    unsupported(m.resolve_set("nope", &true.into()), "config");
    assert!(matches!(
        m.resolve_set("model", &"huge".into()),
        Err(DriverError::InvalidParams { .. })
    ));
    assert!(matches!(
        m.resolve_set("verbose", &"yes".into()),
        Err(DriverError::InvalidParams { .. })
    ));
}

#[test]
fn legacy_modes_use_set_mode() {
    let mut m = ConfigModel::new(Some(&[(PermissionMode::AcceptEdits, "edits".to_owned())]));
    let modes: acp::SessionModeState = serde_json::from_value(json!({
        "currentModeId": "ask",
        "availableModes": [{"id": "ask", "name": "Ask"}, {"id": "edits", "name": "Edits"}]
    }))
    .unwrap();
    m.load(None, Some(&modes));
    assert_eq!(m.permission_modes(), vec![PermissionMode::AcceptEdits]);
    let plan = m
        .resolve_set("permission_mode", &"accept_edits".into())
        .unwrap();
    assert_eq!(
        plan,
        SetPlan::Mode {
            mode_id: "edits".into()
        }
    );
    m.set_value(&plan);
    assert_eq!(
        m.session_config().permission_mode,
        Some(PermissionMode::AcceptEdits)
    );
}

#[test]
fn initial_plans_skip_values_in_effect() {
    let m = sample();
    let wanted = SessionConfig {
        model: Some("fast".into()),
        effort: Some("high".into()),
        permission_mode: Some(PermissionMode::FullAccess),
        ..SessionConfig::default()
    };
    let plans = m.initial_plans(&wanted);
    assert_eq!(
        plans,
        vec![SetPlan::Option {
            config_id: "think".into(),
            value: OptValue::Select("high".into())
        }]
    );
}
