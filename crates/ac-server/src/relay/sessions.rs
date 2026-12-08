//! `session/list` with machines.
//!
//! Without a `project_id` it pages through this server's sessions, then
//! each machine's in the order the machines were added. The cursor says
//! where it is: the store's own cursors are `<ms>:<id>`; the relay's are
//! `relay:<machine id>:<that machine's cursor>` (empty for its first page).
//! With the `project_id` of a relayed project the call is routed
//! ([`super::route`]).
//!
//! A connected machine answers for itself. For one that is not, its
//! sessions as last seen are served from memory, filtered and ordered as
//! its store would (`updated_at` descending, then id), with a cursor of the
//! store's form, so paging can move between the two.

use std::sync::Arc;

use ac_protocol::methods::{SessionListParams, SessionListResult, names};
use ac_protocol::model::SessionSummary;
use ac_protocol::{ErrorObject, MachineId};
use serde_json::Value;

use super::machine::Handle;
use super::reader::connected;
use crate::server::Shared;

const PREFIX: &str = "relay:";
const DEFAULT_LIMIT: u32 = 50;
const MAX_LIMIT: u32 = 500;

fn relay_cursor(m: &MachineId, inner: Option<&str>) -> String {
    format!("{PREFIX}{m}:{}", inner.unwrap_or_default())
}

/// `(machine id, its cursor)` of a relay cursor.
fn parse(cursor: &str) -> Option<(&str, Option<&str>)> {
    let rest = cursor.strip_prefix(PREFIX)?;
    let (m, inner) = rest.split_once(':')?;
    Some((m, Some(inner).filter(|s| !s.is_empty())))
}

/// `session/list` without a `project_id`, when there are machines or the
/// cursor is the relay's. `None` leaves the call to the local handler.
pub(crate) async fn list(
    shared: &Arc<Shared>,
    p: &SessionListParams,
) -> Option<Result<SessionListResult, ErrorObject>> {
    if p.project_id.is_some() {
        return None;
    }
    let relay_cursor = p.cursor.as_deref().and_then(parse);
    if relay_cursor.is_none() && !shared.relay.is_active() {
        return None;
    }
    Some(
        chained(
            shared,
            p,
            relay_cursor.map(|(m, c)| (m.to_owned(), c.map(str::to_owned))),
        )
        .await,
    )
}

async fn chained(
    shared: &Arc<Shared>,
    p: &SessionListParams,
    at: Option<(String, Option<String>)>,
) -> Result<SessionListResult, ErrorObject> {
    let handles = shared.relay.handles();
    let Some((machine, inner)) = at else {
        let local = p.clone();
        let mut page = shared
            .db
            .rpc(move |s| async move { s.list_sessions(local).await })
            .await?;
        if page.next_cursor.is_none() {
            page.next_cursor = handles.first().map(|h| relay_cursor(&h.id, None));
        }
        return Ok(page);
    };
    let Some(i) = handles.iter().position(|h| h.id.as_str() == machine) else {
        // Removed while paging.
        return Ok(SessionListResult {
            items: Vec::new(),
            next_cursor: None,
        });
    };
    let handle = &handles[i];
    let mut q = p.clone();
    q.cursor = inner;
    let mut page = machine_page(handle, q).await?;
    page.next_cursor = match page.next_cursor {
        Some(c) => Some(relay_cursor(&handle.id, Some(&c))),
        None => handles.get(i + 1).map(|h| relay_cursor(&h.id, None)),
    };
    Ok(page)
}

/// One page of a machine's sessions: asked of it when connected, from
/// memory otherwise. Sessions of projects it relays itself are left out.
pub(crate) async fn machine_page(
    handle: &Arc<Handle>,
    q: SessionListParams,
) -> Result<SessionListResult, ErrorObject> {
    let link = handle.link().filter(|_| connected(handle));
    let Some(link) = link else {
        return Ok(held_page(handle, &q));
    };
    let params = serde_json::to_value(&q)
        .map_err(|e| ErrorObject::internal(format!("cannot encode params: {e}")))?;
    let v: Value = link.call(names::SESSION_LIST, params).await?;
    let mut page: SessionListResult = serde_json::from_value(v).map_err(|e| {
        ErrorObject::internal(format!("a machine's session list did not parse: {e}"))
    })?;
    let mut st = handle.lock();
    page.items.retain(|s| !st.hidden.contains(&s.project_id));
    for s in &page.items {
        st.sessions.insert(s.id.clone(), s.clone());
    }
    Ok(page)
}

/// A page of the sessions held in memory, as the machine's store would
/// give it.
pub(crate) fn held_page(handle: &Handle, q: &SessionListParams) -> SessionListResult {
    let after = q.cursor.as_deref().and_then(|c| {
        let (ms, id) = c.split_once(':')?;
        Some((ms.parse::<i64>().ok()?, id.to_owned()))
    });
    let st = handle.lock();
    let mut items: Vec<SessionSummary> = st
        .sessions
        .values()
        .filter(|s| !st.hidden.contains(&s.project_id))
        .filter(|s| q.project_id.as_ref().is_none_or(|p| &s.project_id == p))
        .filter(|s| q.include_archived || !s.archived)
        .filter(|s| q.status.as_ref().is_none_or(|v| v.contains(&s.status)))
        .filter(|s| {
            after.as_ref().is_none_or(|(ms, id)| {
                let m = s.updated_at.unix_millis();
                m < *ms || (m == *ms && s.id.as_str() < id.as_str())
            })
        })
        .cloned()
        .collect();
    drop(st);
    items.sort_by(|a, b| {
        b.updated_at
            .unix_millis()
            .cmp(&a.updated_at.unix_millis())
            .then_with(|| b.id.as_str().cmp(a.id.as_str()))
    });
    let lim = q.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT) as usize;
    let more = items.len() > lim;
    items.truncate(lim);
    let next_cursor = if more {
        items
            .last()
            .map(|s| format!("{}:{}", s.updated_at.unix_millis(), s.id))
    } else {
        None
    };
    SessionListResult { items, next_cursor }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relay_cursors_are_told_apart_from_the_stores() {
        let m = MachineId::generate();
        assert_eq!(parse("1733500000000:ses_x"), None);
        let c = relay_cursor(&m, None);
        assert_eq!(parse(&c), Some((m.as_str(), None)));
        let c = relay_cursor(&m, Some("17:ses_y"));
        assert_eq!(parse(&c), Some((m.as_str(), Some("17:ses_y"))));
    }
}
