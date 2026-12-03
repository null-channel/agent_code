//! Permission rules from configuration (agents.md section 8.3): the
//! `[permissions]` table of the user's `config.toml` and of a trusted
//! project's `.agentcode/config.toml`.
//!
//! ```toml
//! [permissions]
//! rules = [
//!   { action = "execute", resource = "git push*", effect = "deny" },
//!   { action = "fetch",   resource = "https://docs.rs/*", effect = "allow" },
//! ]
//! ```
//!
//! A rule has the shape the native agent parses: `action` (`read`, `edit`,
//! `execute`, `fetch`, `mcp`, `task`), `resource` (a glob) and `effect`
//! (`allow`, `ask`, `deny`), and nothing else. The user's rules apply to
//! every session, the project's to the sessions in that project, on agents
//! whose driver enforces permission rules; they are passed to the driver as
//! the `user_permissions` and `project_permissions` layers, which an agent
//! file cannot override with a `deny` of theirs standing.
//!
//! Rules are checked here, so a malformed one is reported with the file
//! and the rule instead of failing every session later.

use ac_protocol::methods::{PermissionRuleAction, PermissionRuleEffect};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The table holding permission rules.
pub const PERMISSIONS_TABLE: &str = "permissions";
/// The key inside it holding the list of rules.
pub const RULES_KEY: &str = "rules";
/// The native driver's settings key for the user's rules.
pub const USER_RULES_SETTING: &str = "user_permissions";
/// The native driver's settings key for the project's rules.
pub const PROJECT_RULES_SETTING: &str = "project_permissions";

/// One permission rule, as the native agent reads it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PermissionRule {
    /// What it is about.
    pub action: PermissionRuleAction,
    /// A glob over the resource.
    pub resource: String,
    /// What it decides.
    pub effect: PermissionRuleEffect,
}

/// A rule that could not be read: where it is and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleProblem {
    /// The dotted key, for example `permissions.rules[2]` (or
    /// `permissions` for the table itself).
    pub key: String,
    /// What is wrong, naming the rule as written.
    pub message: String,
}

/// A TOML value as it reads in the file, for a message.
fn as_written(v: &toml::Value) -> String {
    match v {
        toml::Value::Table(t) => {
            let parts: Vec<String> = t.iter().map(|(k, v)| format!("{k} = {v}")).collect();
            format!("{{ {} }}", parts.join(", "))
        }
        other => other.to_string(),
    }
}

/// Checks one rule's values.
fn check(rule: &PermissionRule) -> Result<(), String> {
    if !rule.action.is_known() {
        return Err(format!(
            "unknown action `{}` (read, edit, execute, fetch, mcp or task)",
            rule.action
        ));
    }
    if !rule.effect.is_known() {
        return Err(format!(
            "unknown effect `{}` (allow, ask or deny)",
            rule.effect
        ));
    }
    if rule.resource.trim().is_empty() {
        return Err("`resource` is empty".to_owned());
    }
    let path = matches!(
        rule.action,
        PermissionRuleAction::Read | PermissionRuleAction::Edit
    );
    globset::GlobBuilder::new(&rule.resource)
        .literal_separator(path)
        .backslash_escape(true)
        .build()
        .map_err(|e| format!("`resource` is not a valid glob: {}", e.kind()))?;
    Ok(())
}

/// The rules of a `[permissions]` table: those that read, and a problem for
/// each that does not (and for the table's own shape).
pub fn parse_rules(table: &toml::Value) -> (Vec<PermissionRule>, Vec<RuleProblem>) {
    let mut rules = Vec::new();
    let mut problems = Vec::new();
    let Some(t) = table.as_table() else {
        problems.push(RuleProblem {
            key: PERMISSIONS_TABLE.to_owned(),
            message: "must be a table".to_owned(),
        });
        return (rules, problems);
    };
    for k in t.keys().filter(|k| k.as_str() != RULES_KEY) {
        problems.push(RuleProblem {
            key: format!("{PERMISSIONS_TABLE}.{k}"),
            message: "unknown key (only `rules`)".to_owned(),
        });
    }
    let Some(list) = t.get(RULES_KEY) else {
        return (rules, problems);
    };
    let Some(list) = list.as_array() else {
        problems.push(RuleProblem {
            key: format!("{PERMISSIONS_TABLE}.{RULES_KEY}"),
            message: "must be a list of rules".to_owned(),
        });
        return (rules, problems);
    };
    for (i, v) in list.iter().enumerate() {
        let read = PermissionRule::deserialize(v.clone())
            .map_err(|e| e.message().to_owned())
            .and_then(|r| check(&r).map(|()| r));
        match read {
            Ok(r) => rules.push(r),
            Err(why) => problems.push(RuleProblem {
                key: format!("{PERMISSIONS_TABLE}.{RULES_KEY}[{i}]"),
                message: format!("rule {} ({}): {why}", i + 1, as_written(v)),
            }),
        }
    }
    (rules, problems)
}

/// Rules as the native driver's settings take them.
pub fn rules_json(rules: &[PermissionRule]) -> Value {
    Value::Array(
        rules
            .iter()
            .map(|r| serde_json::to_value(r).unwrap_or(Value::Null))
            .collect(),
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn parse(text: &str) -> (Vec<PermissionRule>, Vec<RuleProblem>) {
        let t: toml::Table = toml::from_str(text).unwrap();
        parse_rules(&t["permissions"])
    }

    #[test]
    fn reads_the_documented_shape() {
        let (rules, problems) = parse(
            "[permissions]\nrules = [\n\
             { action = \"execute\", resource = \"git push*\", effect = \"deny\" },\n\
             { action = \"edit\", resource = \"secrets/**\", effect = \"ask\" },\n]\n",
        );
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(rules.len(), 2);
        assert_eq!(rules[0].effect, PermissionRuleEffect::Deny);
        assert_eq!(
            rules_json(&rules)[0],
            serde_json::json!({"action": "execute", "resource": "git push*", "effect": "deny"})
        );
    }

    #[test]
    fn names_each_malformed_rule() {
        let (rules, problems) = parse(
            "[permissions]\nrules = [\n\
             { action = \"fly\", resource = \"*\", effect = \"allow\" },\n\
             { action = \"read\", resource = \"*\", effect = \"maybe\" },\n\
             { action = \"read\", resource = \"a[\", effect = \"deny\" },\n\
             { action = \"read\", effect = \"deny\" },\n\
             { action = \"read\", resource = \"x\", effect = \"deny\", why = 1 },\n\
             { action = \"read\", resource = \"ok\", effect = \"deny\" },\n]\nother = 1\n",
        );
        assert_eq!(rules.len(), 1);
        let keys: Vec<&str> = problems.iter().map(|p| p.key.as_str()).collect();
        assert_eq!(
            keys,
            [
                "permissions.other",
                "permissions.rules[0]",
                "permissions.rules[1]",
                "permissions.rules[2]",
                "permissions.rules[3]",
                "permissions.rules[4]"
            ]
        );
        assert!(problems[1].message.contains("fly"), "{:?}", problems[1]);
        assert!(problems[1].message.contains("rule 1"), "{:?}", problems[1]);
        assert!(problems[2].message.contains("maybe"), "{:?}", problems[2]);
        assert!(problems[3].message.contains("glob"), "{:?}", problems[3]);
        assert!(
            problems[4].message.contains("resource"),
            "{:?}",
            problems[4]
        );
        assert!(problems[5].message.contains("why"), "{:?}", problems[5]);
    }

    #[test]
    fn the_table_must_hold_a_list() {
        let (_, p) = parse("permissions = 3\n");
        assert_eq!(p[0].key, "permissions");
        let (_, p) = parse("[permissions]\nrules = \"x\"\n");
        assert_eq!(p[0].key, "permissions.rules");
    }
}
