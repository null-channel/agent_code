//! Checking tool input against the tool's JSON Schema before the tool runs.
//!
//! Remote `$ref`s are never fetched (the `jsonschema` crate is built without
//! its HTTP and file resolvers). A schema that cannot be compiled, for
//! example one with a remote reference, is not enforced: the input is passed
//! to the tool, and an MCP server still checks it on its side.

use serde_json::Value;

/// A compiled input schema.
pub struct InputValidator {
    inner: Option<jsonschema::Validator>,
}

impl std::fmt::Debug for InputValidator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InputValidator")
            .field("enforced", &self.inner.is_some())
            .finish()
    }
}

/// At most this many schema errors are listed for the model.
const MAX_LISTED: usize = 8;

impl InputValidator {
    /// Compile a schema. A schema that does not compile is not enforced.
    pub fn new(schema: &Value) -> Self {
        let inner = match jsonschema::validator_for(schema) {
            Ok(v) => Some(v),
            Err(err) => {
                tracing::warn!(%err, "tool input schema does not compile; input is not checked");
                None
            }
        };
        Self { inner }
    }

    /// True when the schema compiled and is enforced.
    pub fn is_enforced(&self) -> bool {
        self.inner.is_some()
    }

    /// Check an input. On failure, returns a message for the model listing
    /// what is wrong and where.
    pub fn check(&self, input: &Value) -> Result<(), String> {
        let Some(validator) = &self.inner else {
            return Ok(());
        };
        let mut problems = Vec::new();
        let mut count = 0usize;
        for err in validator.iter_errors(input) {
            count += 1;
            if problems.len() < MAX_LISTED {
                let path = err.instance_path().to_string();
                let at = if path.is_empty() {
                    "/".to_owned()
                } else {
                    path
                };
                problems.push(format!("- at {at}: {err}"));
            }
        }
        if count == 0 {
            return Ok(());
        }
        let mut msg = String::from("Invalid input:\n");
        msg.push_str(&problems.join("\n"));
        if count > problems.len() {
            msg.push_str(&format!("\n- and {} more", count - problems.len()));
        }
        Err(msg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reports_missing_and_wrong_types() {
        let v = InputValidator::new(&json!({
            "type": "object",
            "properties": {"path": {"type": "string"}, "n": {"type": "integer"}},
            "required": ["path"],
        }));
        assert!(v.is_enforced());
        assert!(v.check(&json!({"path": "a"})).is_ok());
        let err = v.check(&json!({"n": "x"})).unwrap_err();
        assert!(err.contains("path"), "{err}");
        assert!(err.contains("/n"), "{err}");
    }

    #[test]
    fn remote_refs_are_not_fetched() {
        let v = InputValidator::new(&json!({"$ref": "https://example.invalid/schema.json"}));
        assert!(!v.is_enforced());
        assert!(v.check(&json!(1)).is_ok());
    }
}
