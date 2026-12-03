//! What `run` prints: the agent's text as it streams, or every event as a
//! JSON line. On a terminal both go through [`crate::output::inert`], so an
//! agent's text cannot drive the terminal; to a pipe or a file the text is
//! written exactly as the agent sent it.

use std::collections::HashMap;
use std::io::Write;

use ac_protocol::ItemId;
use ac_protocol::events::{Event, EventPayload};
use ac_protocol::model::{DeltaChannel, Item, ItemBody};

use crate::error::CliResult;
use crate::output::{Lines, for_terminal};

/// Prints events.
pub struct Printer {
    json: bool,
    /// Whether stdout is a terminal.
    terminal: bool,
    /// Top-level agent messages and how much of each was printed.
    printed: HashMap<ItemId, String>,
    /// Whether the last character written was a newline (or nothing was).
    at_line_start: bool,
}

impl Printer {
    /// A printer of text, or of JSON lines, to a terminal or not.
    pub fn new(json: bool, terminal: bool) -> Self {
        Self {
            json,
            terminal,
            printed: HashMap::new(),
            at_line_start: true,
        }
    }

    fn write(&mut self, s: &str) -> CliResult {
        if s.is_empty() {
            return Ok(());
        }
        let shown = for_terminal(s, self.terminal, Lines::Keep);
        let mut out = std::io::stdout().lock();
        match out.write_all(shown.as_bytes()).and_then(|()| out.flush()) {
            Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => {}
            other => other?,
        }
        self.at_line_start = s.ends_with('\n');
        Ok(())
    }

    /// Prints whatever of `text` was not printed yet for `id`.
    fn catch_up(&mut self, id: &ItemId, text: &str) -> CliResult {
        let done = self.printed.get(id).map_or(0, String::len);
        let rest = match text.get(done..) {
            Some(r) if text.starts_with(self.printed.get(id).map_or("", String::as_str)) => r,
            _ => return Ok(()),
        };
        let rest = rest.to_owned();
        self.printed.entry(id.clone()).or_default().push_str(&rest);
        self.write(&rest)
    }

    fn started(&mut self, item: &Item) -> CliResult {
        if item.parent_id.is_some() {
            return Ok(());
        }
        if let ItemBody::AgentMessage(m) = &item.body {
            if !self.at_line_start {
                self.write("\n")?;
            }
            self.printed.insert(item.id.clone(), String::new());
            self.catch_up(&item.id, &m.text)?;
        }
        Ok(())
    }

    fn completed(&mut self, item: &Item) -> CliResult {
        if let ItemBody::AgentMessage(m) = &item.body
            && item.parent_id.is_none()
        {
            if !self.printed.contains_key(&item.id) {
                self.started(item)?;
            }
            self.catch_up(&item.id, &m.text)?;
            if !self.at_line_start {
                self.write("\n")?;
            }
        }
        Ok(())
    }

    /// Prints one event.
    pub fn event(&mut self, ev: &Event) -> CliResult {
        if self.json {
            let line = serde_json::to_string(ev)?;
            return self.write(&format!("{line}\n"));
        }
        match &ev.payload {
            EventPayload::ItemStarted(d) => self.started(&d.item),
            EventPayload::ItemDelta(d) if d.channel == DeltaChannel::Text => {
                if self.printed.contains_key(&d.item_id) {
                    let text = d.text.clone();
                    self.printed
                        .entry(d.item_id.clone())
                        .or_default()
                        .push_str(&text);
                    self.write(&text)
                } else {
                    Ok(())
                }
            }
            EventPayload::ItemUpdated(d) => match &d.patch.body {
                Some(ItemBody::AgentMessage(m)) if self.printed.contains_key(&d.item_id) => {
                    self.catch_up(&d.item_id, &m.text)
                }
                _ => Ok(()),
            },
            EventPayload::ItemCompleted(d) => self.completed(&d.item),
            _ => Ok(()),
        }
    }

    /// Ends the output with a newline when text was left mid-line.
    pub fn end(&self) -> CliResult {
        if !self.json && !self.at_line_start {
            crate::output::println_out("")?;
        }
        Ok(())
    }
}
