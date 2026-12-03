//! The system prompt and the per-session environment note.
//!
//! The system prompt is the stable prefix of every request (after the tool
//! list): the agent's prompt, the project's `AGENTS.md` when present and
//! the project is trusted (`OpenParams::project_trusted`), and
//! environment facts that do not change during a session (working
//! directory, platform, whether it is a git repository). It is built once
//! when the session opens. Facts that change from run to run (today's date)
//! go into the first user message of the conversation instead, after the
//! cached prefix.

use std::path::Path;

/// The prompt used when neither the session nor the agent gives one.
pub const DEFAULT_PROMPT: &str = "You are a coding agent working in the user's project. \
Use the tools to read, search and change files and to run commands. Read before you edit, \
keep changes focused on what was asked, and check your work when you can (build, run the \
tests). When the task is done, say briefly what you changed.";

/// Largest `AGENTS.md` included, in bytes; longer files are cut.
const MAX_AGENTS_MD: usize = 64 * 1024;

/// Reads the project's `AGENTS.md`, if any.
pub async fn read_agents_md(root: &Path) -> Option<String> {
    let text = tokio::fs::read_to_string(root.join("AGENTS.md"))
        .await
        .ok()?;
    let mut text = text.trim().to_owned();
    if text.is_empty() {
        return None;
    }
    if text.len() > MAX_AGENTS_MD {
        let mut cut = MAX_AGENTS_MD;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text.truncate(cut);
        text.push_str("\n[AGENTS.md was cut here]");
    }
    Some(text)
}

/// Builds the system prompt.
pub fn system_prompt(agent_prompt: Option<&str>, agents_md: Option<&str>, root: &Path) -> String {
    let base = agent_prompt
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .unwrap_or(DEFAULT_PROMPT);
    let mut out = base.to_owned();
    if let Some(md) = agents_md {
        out.push_str("\n\n# Project instructions (AGENTS.md)\n\n");
        out.push_str(md);
    }
    out.push_str("\n\n# Environment\n\n");
    out.push_str(&format!("- Working directory: {}\n", root.display()));
    out.push_str(&format!(
        "- Platform: {} ({})\n",
        std::env::consts::OS,
        std::env::consts::ARCH
    ));
    let git = root.join(".git").exists();
    out.push_str(&format!(
        "- Git repository: {}",
        if git { "yes" } else { "no" }
    ));
    out
}

/// The note put before the first user message of a conversation.
pub fn environment_note() -> String {
    let today = time::OffsetDateTime::now_utc().date();
    format!("<environment>\nToday's date: {today}\n</environment>")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn includes_agents_md_and_facts() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("AGENTS.md"), "Use tabs.\n").unwrap();
        let md = read_agents_md(dir.path()).await;
        let p = system_prompt(Some("Be a reviewer."), md.as_deref(), dir.path());
        assert!(p.starts_with("Be a reviewer."));
        assert!(p.contains("Use tabs."));
        assert!(p.contains("Git repository: no"));
        let p = system_prompt(None, None, dir.path());
        assert!(p.starts_with(DEFAULT_PROMPT));
        assert!(environment_note().contains("Today's date: 2"));
    }
}
