//! Size limits for free text that agents send, applied by the reporting
//! client (so a pasted log never travels) and again by the server.
//! These are coarse caps; the web UI does the visual truncation.

/// Last prompt of a session.
pub const MAX_PROMPT: usize = 2_000;
/// Current tool activity or question waiting for an answer.
pub const MAX_ACTIVITY: usize = 2_000;
/// Claude Code recap ("last known state").
pub const MAX_RECAP: usize = 20_000;
/// The agent's last message.
pub const MAX_MESSAGE: usize = 20_000;
/// Handoff note.
pub const MAX_SUMMARY: usize = 5_000;

/// Trim, and cut to at most `max` characters (ending in `…` when cut).
pub fn clip(s: &str, max: usize) -> String {
    let s = s.trim();
    match s.char_indices().nth(max) {
        None => s.to_string(),
        Some(_) => {
            let end = s.char_indices().nth(max.saturating_sub(1)).map_or(s.len(), |(i, _)| i);
            format!("{}…", &s[..end])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::clip;

    #[test]
    fn clips_by_chars() {
        assert_eq!(clip("  abc  ", 3), "abc");
        assert_eq!(clip("abcd", 3), "ab…");
        assert_eq!(clip("äöüß", 3), "äö…");
        assert_eq!(clip("äöü", 3).chars().count(), 3);
        assert_eq!(clip(&"x".repeat(1_000_000), 2000).chars().count(), 2000);
    }
}
