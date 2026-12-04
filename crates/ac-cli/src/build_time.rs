//! When this program was built.
//!
//! `build.rs` records the time; the server reports it as
//! `ServerIdentity.built_at`, and `agentcode stop --if-older` compares the
//! running server's with this program's own. Two builds of one version
//! differ in it, which the version alone cannot say.

use ac_protocol::Timestamp;

/// For tests: seconds since the Unix epoch to report instead of the time
/// the program was really built. A value that is not a number makes the
/// program report no build time.
pub const TEST_ENV: &str = "AGENTCODE_TEST_BUILT_AT";

/// When this program was built, or `None` when the build did not record it.
pub fn built_at() -> Option<Timestamp> {
    let text = match std::env::var(TEST_ENV) {
        Ok(v) => v,
        Err(_) => env!("AGENTCODE_BUILT_AT").to_owned(),
    };
    from_seconds(&text)
}

fn from_seconds(text: &str) -> Option<Timestamp> {
    let secs = text.trim().parse::<i64>().ok()?;
    Timestamp::from_unix_millis(secs.checked_mul(1000)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seconds_become_a_timestamp_and_anything_else_is_unknown() {
        assert_eq!(
            from_seconds("1700000000").map(|t| t.unix_millis()),
            Some(1_700_000_000_000)
        );
        assert_eq!(from_seconds(""), None);
        assert_eq!(from_seconds("yesterday"), None);
        assert_eq!(from_seconds("99999999999999999999"), None);
    }

    #[test]
    fn this_build_recorded_its_time() {
        assert!(from_seconds(env!("AGENTCODE_BUILT_AT")).is_some());
    }
}
