//! The first prompt of a session started for a card (`nomd start`).

use crate::api::{Node, Ref};
use crate::text::{MAX_PROMPT, clip};

/// Identifies the first prompt of a started session: agents whose hooks
/// don't see the start's environment (Codex runs them in a shared daemon) are
/// matched by it. Whitespace is normalized (quoting, line endings).
pub fn prompt_hash(prompt: &str) -> String {
    use sha2::{Digest, Sha256};
    let normalized = prompt.split_whitespace().collect::<Vec<_>>().join(" ");
    hex::encode(Sha256::digest(normalized.as_bytes()))
}

/// A card the started card depends on.
pub struct Dependency<'a> {
    pub node: &'a Node,
    /// What its session left behind (summary or last state), if any
    pub handoff: Option<&'a str>,
}

/// Everything the agent should know about its card, and what to do when done.
pub fn prompt(card: &Node, desk: &str, refs: &[Ref], deps: &[Dependency<'_>]) -> String {
    let mut p = format!("Work on this task from my nomd desk \"{desk}\" (card #{}):\n\n{}\n", card.id, card.title.trim());
    let body = card.body.trim();
    if !body.is_empty() {
        p.push_str(&format!("\n{body}\n"));
    }
    if !refs.is_empty() {
        p.push_str("\nReferences:\n");
        for r in refs {
            let url = if r.kind == crate::api::RefKind::Card { format!("{} (nomd card)", r.key) } else { r.url.clone() };
            match &r.title {
                Some(t) => p.push_str(&format!("- {t}: {url}\n")),
                None => p.push_str(&format!("- {url}\n")),
            }
        }
    }
    if !deps.is_empty() {
        p.push_str("\nIt depends on:\n");
        for d in deps {
            p.push_str(&format!("- #{} [{}] {}\n", d.node.id, d.node.status, d.node.title.trim()));
            if let Some(h) = d.handoff.map(str::trim).filter(|h| !h.is_empty()) {
                for line in clip(h, 1500).lines() {
                    p.push_str(&format!("  > {line}\n"));
                }
            }
        }
    }
    p.push_str(&format!(
        "\nWhen you are finished, set card #{id} to done with the nomd MCP tool update_node \
         (or to blocked, with the reason in its notes), and write a handoff with set_session_summary.",
        id = card.id
    ));
    clip(&p, MAX_PROMPT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{NodeKind, NodeStatus, RefKind};

    #[test]
    fn prompt_hashes() {
        let h = prompt_hash("Work on this:\n\n  Fix it's bug\n");
        assert_eq!(h.len(), 64);
        assert_eq!(h, prompt_hash("Work on this: Fix it's bug"));
        assert_eq!(h, prompt_hash("Work on this:\r\n\r\nFix it's bug"));
        assert_ne!(h, prompt_hash("Work on this: Fix its bug"));
    }

    fn node(id: i64, title: &str, status: NodeStatus) -> Node {
        Node {
            id,
            desk_id: 1,
            kind: NodeKind::Task,
            title: title.into(),
            body: String::new(),
            status,
            color: None,
            x: 0.0,
            y: 0.0,
            w: 1.0,
            h: 1.0,
            session_id: None,
            target_desk_id: None,
            hidden: false,
            updated_at: None,
            version: 1,
        }
    }

    #[test]
    fn contains_card_refs_and_dependencies() {
        let mut card = node(42, "Fix login", NodeStatus::Todo);
        card.body = "Safari only".into();
        let dep = node(7, "Find the cause", NodeStatus::Done);
        let refs = vec![Ref {
            id: 1,
            node_id: 42,
            desk_id: 1,
            kind: RefKind::GithubIssue,
            key: "o/r#5".into(),
            url: "https://github.com/o/r/issues/5".into(),
            title: Some("Login broken".into()),
            ..Default::default()
        }];
        let p = prompt(&card, "Work", &refs, &[Dependency { node: &dep, handoff: Some("cookie is lost") }]);
        for want in ["card #42", "Fix login", "Safari only", "Login broken: https://github.com/o/r/issues/5", "#7 [done] Find the cause", "> cookie is lost", "update_node"] {
            assert!(p.contains(want), "{want:?} missing in {p}");
        }
    }

    #[test]
    fn clipped() {
        let mut card = node(1, "t", NodeStatus::Todo);
        card.body = "x".repeat(10 * MAX_PROMPT);
        assert!(prompt(&card, "d", &[], &[]).len() <= MAX_PROMPT + 4);
    }
}
