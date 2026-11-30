//! Changing items in progress: patches and deltas.
//!
//! Two different patch semantics exist, one on each side of the server:
//!
//! - **Client side** (`item.updated`): the server always sends the item's
//!   complete current body, including the text accumulated from deltas, so a
//!   client replaces the body and nothing else. Use [`Item::apply_patch`].
//! - **Driver side** (`item_updated`): a driver's patch body may leave the
//!   delta-fed fields empty, meaning "keep what has accumulated". The server
//!   merges it into its current item with [`Item::merge_driver_patch`], then
//!   publishes the merged, complete body to clients.
//!
//! Deltas (`item.delta`, `item_delta`) append to one field and are applied
//! with [`Item::apply_delta`] on both sides.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::model::content::{ContentBlock, ToolContent, ToolTerminal};
use crate::model::item::{DeltaChannel, Item, ItemBody, ItemStatus};

/// A change to an item in progress (`item.updated`, driver `item_updated`).
///
/// Each present member replaces the item's current value; absent members are
/// unchanged. `body`, when present, replaces every kind-specific field at
/// once (its `kind` must equal the item's), so fields can be cleared by
/// leaving them out of the new body.
///
/// From the server (`item.updated`) `body` is always complete, including the
/// text accumulated from deltas: a client replaces the body
/// ([`Item::apply_patch`]).
///
/// From a driver (`item_updated`), the body still replaces every field: in
/// particular a tool call's `content` always replaces the whole list, so a
/// driver resends every block it wants kept (an empty `content` clears it).
/// "Empty means keep what has accumulated" applies only to two fields
/// ([`Item::merge_driver_patch`]):
///
/// - an empty `text` of an `agent_message` or `reasoning` body;
/// - an empty `output` of a `terminal` block, and only when the patch has
///   the same number of terminal blocks as the current body with the same
///   `command` values in the same order. Otherwise the patch applies as
///   given.
///
/// Drivers leave those fields empty unless they mean to replace them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ItemPatch {
    /// The new status. Absent when unchanged. A final status normally
    /// arrives with `item.completed` instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<ItemStatus>,
    /// The new kind-specific fields, complete (see the type's documentation
    /// for the driver-side exception). Absent when unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<ItemBody>,
}

impl ItemPatch {
    /// Client-side application: replaces the status and the body with the
    /// patch's. Returns `false`, and leaves both unchanged, when the patch's
    /// body has a different kind.
    pub fn apply(&self, status: &mut ItemStatus, body: &mut ItemBody) -> bool {
        if let Some(new) = &self.body {
            if new.tag() != body.tag() {
                return false;
            }
            *body = new.clone();
        }
        if let Some(s) = &self.status {
            *status = s.clone();
        }
        true
    }

    /// Driver-side application: like [`ItemPatch::apply`], except that the
    /// patch body is merged with [`merge_driver_body`] so delta-fed fields
    /// the driver left empty keep what has accumulated.
    pub fn merge_driver(&self, status: &mut ItemStatus, body: &mut ItemBody) -> bool {
        if let Some(new) = &self.body {
            if new.tag() != body.tag() {
                return false;
            }
            *body = merge_driver_body(body, new.clone());
        }
        if let Some(s) = &self.status {
            *status = s.clone();
        }
        true
    }
}

/// Merges a driver's patch body into the current body. The patch replaces
/// every field (a tool call's `content` replaces the whole list), except:
///
/// - an empty `text` of an agent message or reasoning body keeps the current
///   text;
/// - an empty `output` of a `terminal` block keeps the current output of the
///   matching block, but only when the patch's terminal blocks match the
///   current ones exactly: the same number, with the same `command` values in
///   the same order (other blocks in between do not matter). Otherwise the
///   patch applies as given, so one command's output never moves under
///   another.
///
/// Bodies of different kinds are not merged: the patch is returned as is
/// (callers check the kind first).
pub fn merge_driver_body(current: &ItemBody, mut patch: ItemBody) -> ItemBody {
    match (current, &mut patch) {
        (ItemBody::AgentMessage(cur), ItemBody::AgentMessage(new)) if new.text.is_empty() => {
            new.text.clone_from(&cur.text);
        }
        (ItemBody::Reasoning(cur), ItemBody::Reasoning(new)) if new.text.is_empty() => {
            new.text.clone_from(&cur.text);
        }
        (ItemBody::ToolCall(cur), ItemBody::ToolCall(new)) => {
            let current: Vec<&ToolTerminal> = terminals(&cur.content).collect();
            let same_commands = {
                let patch: Vec<&ToolTerminal> = terminals(&new.content).collect();
                patch.len() == current.len()
                    && patch
                        .iter()
                        .zip(&current)
                        .all(|(p, c)| p.command == c.command)
            };
            if same_commands {
                let mut olds = current.into_iter();
                for block in &mut new.content {
                    if let ToolContent::Terminal(t) = block
                        && let Some(old) = olds.next()
                        && t.output.is_empty()
                    {
                        t.output.clone_from(&old.output);
                    }
                }
            }
        }
        _ => {}
    }
    patch
}

/// The terminal blocks of a tool call's content, in order.
fn terminals(content: &[ToolContent]) -> impl Iterator<Item = &ToolTerminal> {
    content.iter().filter_map(|c| match c {
        ToolContent::Terminal(t) => Some(t),
        _ => None,
    })
}

impl Item {
    /// Client-side: applies an `item.updated` patch by replacing the status
    /// and the body. See [`ItemPatch::apply`].
    pub fn apply_patch(&mut self, patch: &ItemPatch) -> bool {
        patch.apply(&mut self.status, &mut self.body)
    }

    /// Server-side: merges a driver's `item_updated` patch, keeping
    /// accumulated delta text the driver left empty. See
    /// [`ItemPatch::merge_driver`].
    pub fn merge_driver_patch(&mut self, patch: &ItemPatch) -> bool {
        patch.merge_driver(&mut self.status, &mut self.body)
    }

    /// Appends delta text to the channel's field. Returns `false` when the
    /// item has no such field (wrong kind, or no `terminal` block for
    /// `output`) or the channel is unknown.
    pub fn apply_delta(&mut self, channel: &DeltaChannel, text: &str) -> bool {
        apply_delta(&mut self.body, channel, text)
    }

    /// Leaves out the `data` of every `image` block of a `user_message`
    /// item, keeping `media_type` and `size`, so the item fits in a message.
    /// The server does this when sending items in snapshots, replays, pages
    /// and events; `session/item` returns the full item. Returns `true` when
    /// anything was left out.
    pub fn elide_image_data(&mut self) -> bool {
        let ItemBody::UserMessage(m) = &mut self.body else {
            return false;
        };
        let mut changed = false;
        for block in &mut m.content {
            if let ContentBlock::Image(img) = block
                && let Some(data) = img.data.take()
            {
                if img.size.is_none() {
                    // Base64 is 4 characters per 3 bytes, minus padding.
                    let pad = data.bytes().rev().take_while(|b| *b == b'=').count();
                    img.size = Some((data.len() / 4 * 3).saturating_sub(pad) as u64);
                }
                changed = true;
            }
        }
        changed
    }
}

/// Appends delta text to the channel's field of a body. See
/// [`Item::apply_delta`].
pub fn apply_delta(body: &mut ItemBody, channel: &DeltaChannel, text: &str) -> bool {
    match (channel, body) {
        (DeltaChannel::Text, ItemBody::AgentMessage(m)) => m.text.push_str(text),
        (DeltaChannel::Text, ItemBody::Reasoning(r)) => r.text.push_str(text),
        (DeltaChannel::Output, ItemBody::ToolCall(t)) => {
            let last = t.content.iter_mut().rev().find_map(|c| match c {
                ToolContent::Terminal(term) => Some(term),
                _ => None,
            });
            match last {
                Some(term) => term.output.push_str(text),
                None => return false,
            }
        }
        _ => return false,
    }
    true
}
