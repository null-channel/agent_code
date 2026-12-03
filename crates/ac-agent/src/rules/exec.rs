//! Deciding a command line (`execute`).
//!
//! The line is read with [`super::shell`] and every simple command in it,
//! including those inside substitutions, `bash -c` strings and wrappers, is
//! checked against the deny and ask rules in all its forms (see
//! [`super::command`]). Then:
//!
//! - an `allow` naming exactly this line (an "always allow" answer) or `*`
//!   holds as it is;
//! - otherwise every simple command must be allowed on its own, and a
//!   pattern allow (`git diff*`) holds for a command only when the command
//!   has nothing the pattern cannot account for: no expansion or
//!   substitution, no redirection that writes a file, no leading
//!   assignment-only command, no glob that could expand to an option, and
//!   no argument that makes the command write files or run commands
//!   (`--output`, `--no-index`, `-exec`, … see
//!   [`super::command::risky_option`]), unless the pattern itself spells
//!   that argument out;
//! - a line the reader cannot fully account for (`case`, functions,
//!   arithmetic commands, unclosed quotes) is allowed only by `*`, and only
//!   when no rule other than the mode defaults denies or asks for a
//!   command; otherwise it asks (or is refused where the mode refuses
//!   commands).

use super::command::{self, Facts};
use super::compiled::Compiled;
use super::shell::{self, Parsed, Simple};
use super::{Decision, Effect, Layer, RuleAction, RuleSet, escape};

/// Most `bash -c`-style strings read for one line.
const MAX_SCRIPTS: usize = 64;

impl RuleSet {
    pub(super) fn evaluate_execute(&self, line: &str) -> Decision {
        let (whole, whole_rule) = self.evaluate_one(RuleAction::Execute, line);
        if whole.effect == Effect::Deny {
            return whole;
        }
        let mut parsed = shell::parse(line);
        let (guard, top_facts) = match self.guard_commands(&mut parsed) {
            Ok(v) => v,
            Err(denied) => return denied,
        };
        let exact = whole_rule.is_some_and(|c| c.rule.resource == escape(line));
        if whole.effect == Effect::Allow && exact {
            return whole;
        }
        if parsed.unsupported.is_some() {
            let d = self.without_patterns(line);
            if d.effect == Effect::Allow && self.has_execute_guards() {
                return Decision {
                    effect: Effect::Ask,
                    layer: d.layer,
                };
            }
            return d;
        }
        if let Some(g) = guard {
            return g;
        }
        if parsed.commands.is_empty() {
            return whole;
        }
        let mut result: Option<Decision> = None;
        for (cmd, facts) in parsed.commands.iter().zip(&top_facts) {
            let d = self.decide_command(cmd, facts);
            match d.effect {
                Effect::Deny => return d,
                Effect::Ask => {
                    if result.as_ref().is_none_or(|r| r.effect == Effect::Allow) {
                        result = Some(d);
                    }
                }
                Effect::Allow => {
                    result.get_or_insert(d);
                }
            }
        }
        result.unwrap_or(whole)
    }

    /// Checks every command, nested ones and the strings they run included,
    /// against deny and ask rules. `Err` with the denial; otherwise the
    /// strictest ask from an explicit rule, and the facts of the top-level
    /// commands in order.
    fn guard_commands(
        &self,
        parsed: &mut Parsed,
    ) -> Result<(Option<Decision>, Vec<Facts>), Decision> {
        let mut guard: Option<Decision> = None;
        let mut queue: Vec<Simple> = parsed
            .commands
            .iter()
            .chain(parsed.nested.iter())
            .cloned()
            .collect();
        let top = parsed.commands.len();
        let mut top_facts = Vec::with_capacity(top);
        let mut scripts = 0usize;
        let mut k = 0;
        while k < queue.len() {
            let facts = command::facts(&queue[k]);
            if guard.is_none()
                && command::runs_unknown(&queue[k], &facts)
                && self.has_execute_guards()
            {
                // A deny rule cannot see what this runs: the person decides.
                guard = Some(Decision {
                    effect: Effect::Ask,
                    layer: None,
                });
            }
            for form in &facts.forms {
                let (d, rule) = self.evaluate_one(RuleAction::Execute, form);
                match d.effect {
                    Effect::Deny => return Err(d),
                    Effect::Ask if rule.is_some_and(|r| r.layer != Layer::Default) => {
                        guard.get_or_insert(d);
                    }
                    _ => {}
                }
            }
            for s in &facts.scripts {
                scripts += 1;
                if scripts > MAX_SCRIPTS {
                    parsed
                        .unsupported
                        .get_or_insert_with(|| "too many nested shell strings".to_owned());
                    break;
                }
                let mut sub = Parsed::default();
                shell::parse_into(s, 1, false, &mut sub);
                if let Some(u) = sub.unsupported {
                    parsed.unsupported.get_or_insert(u);
                }
                queue.extend(sub.commands);
                queue.extend(sub.nested);
            }
            if k < top {
                top_facts.push(facts);
            }
            k += 1;
        }
        Ok((guard, top_facts))
    }

    /// One top-level simple command: its allow form against the rules, and
    /// whether a pattern allow may cover it.
    fn decide_command(&self, cmd: &Simple, facts: &Facts) -> Decision {
        let form = command::allow_form(cmd);
        let (d, rule) = self.evaluate_one(RuleAction::Execute, &form);
        let Some(rule) = rule else {
            return d;
        };
        if d.effect != Effect::Allow || rule.universal {
            return d;
        }
        if command::opaque(cmd).is_some() {
            return self.without_patterns(&form);
        }
        for argv in &facts.argvs {
            if let Some(opt) = command::risky_option(argv)
                && !spells_out(&rule.rule.resource, &opt)
            {
                return self.without_patterns(&form);
            }
        }
        d
    }

    /// The decision when pattern allows do not count: from the last
    /// matching rule among the others. Allow only from `*`; deny only from
    /// the mode's defaults (plan mode); otherwise ask.
    fn without_patterns(&self, form: &str) -> Decision {
        let mut last: Option<&Compiled> = None;
        for c in &self.rules {
            if c.rule.action != RuleAction::Execute
                || (c.rule.effect == Effect::Allow && (!c.universal || c.layer == Layer::Inherited))
                || !c.matches(form, None)
            {
                continue;
            }
            last = Some(c);
        }
        match last {
            // A configured deny that the pattern allow overrode is a
            // catch-all (a specific one denied in `guard_commands`): the
            // person decides. The mode's own refusal (plan mode) stands.
            Some(c) if c.rule.effect == Effect::Deny && c.layer != Layer::Default => Decision {
                effect: Effect::Ask,
                layer: Some(c.layer),
            },
            Some(c) => Decision {
                effect: c.rule.effect,
                layer: Some(c.layer),
            },
            None => Decision {
                effect: Effect::Ask,
                layer: None,
            },
        }
    }

    /// True when a rule beyond the mode defaults denies or asks for some
    /// command: a guard rail that an unreadable line must not slip past.
    fn has_execute_guards(&self) -> bool {
        self.rules.iter().any(|c| {
            c.rule.action == RuleAction::Execute
                && c.layer != Layer::Default
                && c.rule.effect != Effect::Allow
        })
    }
}

/// Whether a pattern spells out a risky argument as one of its own words
/// (`sort -o sorted.txt *` for `-o`), so the rule's author allowed it.
/// `--compressed` does not spell out `-c`.
fn spells_out(pattern: &str, opt: &str) -> bool {
    pattern.split_whitespace().any(|w| {
        let w = w.trim_matches(|c| c == '\'' || c == '"');
        w == opt
            || w.strip_prefix(opt)
                .is_some_and(|rest| rest.starts_with('='))
            || (opt.len() == 2 && !w.starts_with("--") && w.starts_with(opt))
    })
}

#[cfg(test)]
#[path = "exec_tests.rs"]
mod tests;
