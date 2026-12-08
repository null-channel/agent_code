//! What the relay keeps in the store, as two settings (no schema change):
//! the machines, and the order of the projects across every computer. And
//! the checks on what `machine/add` is given.

use ac_protocol::model::{MachineTarget, SshTarget};
use ac_protocol::{ErrorObject, MachineId, ProjectId, Timestamp};
use ac_store::SettingKey;
use serde::{Deserialize, Serialize};

use crate::db::Db;

/// A machine as it is kept: what `machine/add` was given.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SavedMachine {
    pub id: MachineId,
    pub name: String,
    pub target: MachineTarget,
    pub created_at: Timestamp,
}

/// The machines, in the order they were added.
pub(crate) const MACHINES: SettingKey<Vec<SavedMachine>> = SettingKey::new("relay.machines");

/// The projects' order across every computer: ids, local and relayed.
pub(crate) const PROJECT_ORDER: SettingKey<Vec<ProjectId>> = SettingKey::new("relay.project_order");

pub(crate) async fn load_machines(db: &Db) -> Result<Vec<SavedMachine>, ErrorObject> {
    Ok(db
        .rpc(|s| async move { s.setting(MACHINES).await })
        .await?
        .unwrap_or_default())
}

pub(crate) async fn save_machines(db: &Db, machines: Vec<SavedMachine>) -> Result<(), ErrorObject> {
    db.rpc(move |s| async move { s.set_setting(MACHINES, machines).await })
        .await
}

pub(crate) async fn load_order(db: &Db) -> Result<Vec<ProjectId>, ErrorObject> {
    Ok(db
        .rpc(|s| async move { s.setting(PROJECT_ORDER).await })
        .await?
        .unwrap_or_default())
}

pub(crate) async fn save_order(db: &Db, order: Vec<ProjectId>) -> Result<(), ErrorObject> {
    db.rpc(move |s| async move { s.set_setting(PROJECT_ORDER, order).await })
        .await
}

/// Refuses a value `ssh` could read as something else: empty, beginning
/// with `-`, or holding white space or control characters.
fn check_word(field: &str, value: &str) -> Result<(), ErrorObject> {
    let bad = if value.is_empty() {
        Some("is empty")
    } else if value.starts_with('-') {
        Some("may not begin with `-`")
    } else if value.chars().any(|c| c.is_whitespace() || c.is_control()) {
        Some("may not hold white space or control characters")
    } else {
        None
    };
    match bad {
        Some(why) => Err(ErrorObject::invalid_param(
            field,
            format!("`{field}` {why}"),
        )),
        None => Ok(()),
    }
}

/// Checks an SSH target from `machine/add`, and normalizes it: a command
/// that is `agentcode` is the default, kept as absent, so that the same
/// machine is recognised however it was given.
pub(crate) fn check_target(t: &SshTarget) -> Result<SshTarget, ErrorObject> {
    check_word("ssh.host", &t.host)?;
    if let Some(c) = &t.command {
        check_word("ssh.command", c)?;
    }
    Ok(SshTarget {
        host: t.host.clone(),
        command: t
            .command
            .clone()
            .filter(|c| c != super::connector::DEFAULT_COMMAND),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(host: &str, command: Option<&str>) -> SshTarget {
        SshTarget {
            host: host.into(),
            command: command.map(Into::into),
        }
    }

    #[test]
    fn hosts_and_commands_ssh_could_misread_are_refused() {
        for bad in ["", "-oProxyCommand=x", "dev box", "dev\tbox", "dev\u{7}box"] {
            assert!(check_target(&t(bad, None)).is_err(), "{bad:?}");
            assert!(check_target(&t("devbox", Some(bad))).is_err(), "{bad:?}");
        }
        assert!(check_target(&t("me@devbox.example:22", Some("~/bin/agentcode"))).is_ok());
        assert_eq!(
            check_target(&t("devbox", Some("agentcode"))).unwrap(),
            t("devbox", None)
        );
    }
}
