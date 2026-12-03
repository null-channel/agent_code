//! Tool names as the model sees them.
//!
//! Model APIs restrict tool names. The Anthropic Messages API requires
//! `^[a-zA-Z0-9_-]{1,128}$` (tool definition reference, checked
//! 2026-12-03); OpenAI-style APIs allow the same characters but at most 64
//! of them. The loop uses the intersection: letters, digits, `_` and `-`,
//! at most 64 characters, for every provider.
//!
//! Internal names that already fit keep their name (every built-in does).
//! Others, such as the MCP tool `github/create_issue`, have every other
//! character replaced by `_` (`github_create_issue`) and are cut to fit.
//! When that collides with a name already taken, a numeric suffix is added
//! (`github_create_issue_2`). The mapping is built from the whole tool list
//! in a fixed order, so it is the same on every request of a session and
//! translating back is exact.

use std::collections::{BTreeMap, HashSet};

/// The longest name the loop sends.
pub const MAX_NAME: usize = 64;

/// True when `name` is acceptable to every supported model API.
pub fn is_valid(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn sanitize(name: &str) -> String {
    let mut out: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if out.is_empty() {
        out.push_str("tool");
    }
    out.truncate(MAX_NAME);
    out
}

/// A two-way map between internal tool names and model-facing names.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToolNames {
    to_model: BTreeMap<String, String>,
    from_model: BTreeMap<String, String>,
}

impl ToolNames {
    /// Builds the map for a tool list. Names that already fit are claimed
    /// first, then the rest are translated in the order given.
    pub fn new<'a>(internal: impl IntoIterator<Item = &'a str>) -> Self {
        let names: Vec<&str> = internal.into_iter().collect();
        let mut taken: HashSet<String> = HashSet::new();
        let mut map = Self::default();
        for n in names.iter().filter(|n| is_valid(n)) {
            if taken.insert((*n).to_owned()) {
                map.insert(n, n);
            }
        }
        for n in names.iter().filter(|n| !is_valid(n)) {
            if map.to_model.contains_key(*n) {
                continue;
            }
            let base = sanitize(n);
            let mut candidate = base.clone();
            let mut i = 2u32;
            while taken.contains(&candidate) {
                let suffix = format!("_{i}");
                let mut b = base.clone();
                b.truncate(MAX_NAME - suffix.len());
                candidate = format!("{b}{suffix}");
                i += 1;
            }
            taken.insert(candidate.clone());
            map.insert(n, &candidate);
        }
        map
    }

    fn insert(&mut self, internal: &str, model: &str) {
        self.to_model.insert(internal.to_owned(), model.to_owned());
        self.from_model
            .insert(model.to_owned(), internal.to_owned());
    }

    /// The model-facing name of an internal tool name.
    pub fn to_model(&self, internal: &str) -> Option<&str> {
        self.to_model.get(internal).map(String::as_str)
    }

    /// The internal name a model-facing name stands for.
    pub fn from_model(&self, model: &str) -> Option<&str> {
        self.from_model.get(model).map(String::as_str)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_names_are_kept_and_others_translated() {
        let n = ToolNames::new(["read", "github/create_issue", "bash"]);
        assert_eq!(n.to_model("read"), Some("read"));
        assert_eq!(
            n.to_model("github/create_issue"),
            Some("github_create_issue")
        );
        assert_eq!(
            n.from_model("github_create_issue"),
            Some("github/create_issue")
        );
    }

    #[test]
    fn collisions_get_suffixes() {
        let n = ToolNames::new(["a_b", "a/b", "a.b", "a b"]);
        assert_eq!(n.to_model("a_b"), Some("a_b"));
        assert_eq!(n.to_model("a/b"), Some("a_b_2"));
        assert_eq!(n.to_model("a.b"), Some("a_b_3"));
        assert_eq!(n.to_model("a b"), Some("a_b_4"));
        for m in ["a_b", "a_b_2", "a_b_3", "a_b_4"] {
            assert!(n.from_model(m).is_some());
        }
    }

    #[test]
    fn long_names_are_cut_and_stay_unique() {
        let long_a = format!("srv/{}", "x".repeat(100));
        let long_b = format!("srv.{}", "x".repeat(100));
        let n = ToolNames::new([long_a.as_str(), long_b.as_str()]);
        let a = n.to_model(&long_a).unwrap();
        let b = n.to_model(&long_b).unwrap();
        assert!(is_valid(a) && is_valid(b));
        assert_ne!(a, b);
        assert_eq!(n.from_model(b), Some(long_b.as_str()));
    }

    #[test]
    fn unicode_is_replaced() {
        let n = ToolNames::new(["dé/jà"]);
        assert_eq!(n.to_model("dé/jà"), Some("d__j_"));
    }
}
