//! A machine's server feed, republished on this server's: its
//! `session.created`, `session.changed`, `session.deleted` and
//! `project.changed` (the project stamped with the machine and its place in
//! this server's order). Its `agent.changed` is not: an agent has no
//! machine in its shape. What belongs to a project the machine itself
//! relays is left out (one hop).
//!
//! Also what comes back in a passed-on call's answer: a `Project` gets its
//! `machine_id` and `position`, and a session or project it names is
//! remembered as the machine's.

use std::sync::Arc;

use ac_protocol::events::{Event, EventPayload};
use ac_protocol::model::Project;
use serde_json::Value;

use super::machine::Handle;
use super::order;
use crate::server::Shared;

/// Handles one event of the machine's server feed.
pub(crate) async fn server_event(shared: &Arc<Shared>, handle: &Arc<Handle>, e: Event) {
    let payload = match e.payload {
        EventPayload::SessionCreated(d) => {
            let mut st = handle.lock();
            if st.hidden.contains(&d.session.project_id) {
                return;
            }
            st.sessions.insert(d.session.id.clone(), d.session.clone());
            EventPayload::SessionCreated(d)
        }
        EventPayload::SessionChanged(d) => {
            let mut st = handle.lock();
            if st.hidden.contains(&d.session.project_id) {
                return;
            }
            st.sessions.insert(d.session.id.clone(), d.session.clone());
            EventPayload::SessionChanged(d)
        }
        EventPayload::SessionDeleted(d) => {
            let mut st = handle.lock();
            if st.hidden.contains(&d.session.project_id) {
                return;
            }
            st.sessions.remove(&d.session.id);
            EventPayload::SessionDeleted(d)
        }
        EventPayload::ProjectChanged(mut d) => {
            if d.project.machine_id.is_some() {
                let mut st = handle.lock();
                st.hidden.insert(d.project.id.clone());
                st.projects.remove(&d.project.id);
                return;
            }
            d.project.machine_id = Some(handle.id.clone());
            {
                let mut st = handle.lock();
                if d.removed {
                    st.projects.remove(&d.project.id);
                } else {
                    st.projects.insert(d.project.id.clone(), d.project.clone());
                }
            }
            if !d.removed {
                d.project.position = order::position_of(shared, &d.project).await;
            }
            EventPayload::ProjectChanged(d)
        }
        // `agent.changed`, `machine.changed` (one hop) and anything newer.
        _ => return,
    };
    shared.feed.publish_relayed(payload);
}

/// What a passed-on call's answer becomes on its way back.
pub(crate) async fn adopt(shared: &Arc<Shared>, handle: &Arc<Handle>, mut v: Value) -> Value {
    if let Some(s) = super::reader::session_of(&v) {
        let mut st = handle.lock();
        if !st.hidden.contains(&s.project_id) {
            st.sessions.insert(s.id.clone(), s);
        }
    }
    let Some(slot) = v.get_mut("project") else {
        return v;
    };
    let Ok(mut project) = serde_json::from_value::<Project>(slot.clone()) else {
        return v;
    };
    project.machine_id = Some(handle.id.clone());
    handle
        .lock()
        .projects
        .insert(project.id.clone(), project.clone());
    project.position = order::position_of(shared, &project).await;
    if let Ok(stamped) = serde_json::to_value(&project) {
        *slot = stamped;
    }
    v
}
