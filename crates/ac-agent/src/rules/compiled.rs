//! Rules compiled for matching: path globs (also case-folded for `deny`
//! and `ask`), the word boundary of command prefix allows, and parsed URL
//! patterns.

use std::path::Path;

use globset::{GlobBuilder, GlobMatcher};

use super::fetch::{FetchUrl, UrlPattern};
use super::{Effect, Layer, Rule, RuleAction, escape};

#[derive(Debug, Clone)]
pub(super) struct Compiled {
    pub(super) rule: Rule,
    pub(super) layer: Layer,
    matcher: Option<GlobMatcher>,
    /// Paths: the case-insensitive matcher used by `deny` and `ask`.
    folded: Option<GlobMatcher>,
    /// Commands: an `allow` ending in `word*` matches `word` alone or
    /// followed by a space.
    boundary: Option<(GlobMatcher, GlobMatcher)>,
    /// URLs: the parsed pattern.
    pub(super) url: Option<UrlPattern>,
    pub(super) universal: bool,
    /// For [`Layer::Inherited`]: which ancestor's list (from 1).
    pub(super) group: usize,
}

impl Compiled {
    pub(super) fn new(rule: &Rule, layer: Layer, root: &Path) -> Self {
        let universal = is_universal(&rule.resource);
        let folded = (rule.action.is_path() && rule.effect != Effect::Allow)
            .then(|| compile(rule, root, true))
            .flatten();
        let boundary = (rule.action == RuleAction::Execute && rule.effect == Effect::Allow)
            .then(|| word_prefix(&rule.resource))
            .flatten()
            .and_then(|p| {
                let alone = glob(p, false, false)?;
                let spaced = glob(&format!("{p} *"), false, false)?;
                Some((alone, spaced))
            });
        let url = (rule.action == RuleAction::Fetch && !universal)
            .then(|| UrlPattern::parse(&rule.resource))
            .flatten();
        Self {
            rule: rule.clone(),
            layer,
            matcher: compile(rule, root, false),
            folded,
            boundary,
            url,
            universal,
            group: 0,
        }
    }

    /// Whether the rule matches `resource` (`url`: the parsed URL of a
    /// `fetch`).
    pub(super) fn matches(&self, resource: &str, url: Option<&FetchUrl>) -> bool {
        let Some(m) = &self.matcher else {
            return false;
        };
        let allow = self.rule.effect == Effect::Allow;
        match self.rule.action {
            RuleAction::Read | RuleAction::Edit => {
                m.is_match(resource) || self.folded.as_ref().is_some_and(|f| f.is_match(resource))
            }
            RuleAction::Execute => match &self.boundary {
                Some((alone, spaced)) => alone.is_match(resource) || spaced.is_match(resource),
                None => m.is_match(resource),
            },
            RuleAction::Fetch if self.universal => true,
            RuleAction::Fetch => {
                let parts = match (&self.url, url) {
                    (Some(p), Some(u)) => p.matches(u, allow),
                    _ => false,
                };
                parts || (!allow && m.is_match(resource))
            }
            RuleAction::Mcp | RuleAction::Task => m.is_match(resource),
        }
    }
}

/// `git diff` for `git diff*`: the words before a trailing `*` that
/// directly follows a word character (not a space, a glob or an escape).
fn word_prefix(pattern: &str) -> Option<&str> {
    let p = pattern.strip_suffix('*')?;
    let last = p.chars().last()?;
    let escaped = p.ends_with('\\') && !p.ends_with("\\\\");
    (!last.is_whitespace()
        && !"*?]}".contains(last)
        && !escaped
        && !p.contains(['*', '?', '[', '{']))
    .then_some(p)
}

pub(super) fn is_universal(pattern: &str) -> bool {
    matches!(pattern, "*" | "**" | "/**")
}

fn glob(pattern: &str, separator: bool, folded: bool) -> Option<GlobMatcher> {
    GlobBuilder::new(pattern)
        .literal_separator(separator)
        .backslash_escape(true)
        .case_insensitive(folded)
        .build()
        .ok()
        .map(|g| g.compile_matcher())
}

pub(super) fn compile(rule: &Rule, root: &Path, folded: bool) -> Option<GlobMatcher> {
    let pattern = if rule.action.is_path() && !rule.resource.starts_with('/') {
        let root = escape(&root.to_string_lossy());
        let rel = rule.resource.trim_start_matches("./");
        if rel == "*" || rel == "**" {
            // The root itself as well as everything under it.
            let root = root.trim_end_matches('/');
            format!("{{{root},{root}/**}}")
        } else {
            format!("{}/{rel}", root.trim_end_matches('/'))
        }
    } else {
        rule.resource.clone()
    };
    glob(&pattern, rule.action.is_path(), folded)
}
