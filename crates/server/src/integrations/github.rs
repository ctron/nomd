//! GitHub REST API (github.com and GitHub Enterprise).

use super::{Conn, FetchError, Item, SEARCH_LIMIT, str_at};
use nomd_common::api::{NodeKind, RefKind, RefStatus};
use serde_json::Value;

/// `https://host/owner/repo/(issues|pull)/12` → (owner, repo, 12)
pub fn parse_url(url: &str) -> Option<(String, String, u64)> {
    let rest = url.split_once("://")?.1;
    let path = rest.split_once('/')?.1.split(['?', '#']).next()?;
    match path.split('/').filter(|s| !s.is_empty()).collect::<Vec<_>>().as_slice() {
        [owner, repo, "issues" | "pull", n, ..] => Some((owner.to_string(), repo.to_string(), n.parse().ok()?)),
        _ => None,
    }
}

pub async fn fetch(c: &Conn<'_>, owner: &str, repo: &str, number: u64) -> Result<Item, FetchError> {
    // the issues endpoint also covers PRs (with `pull_request.merged_at` and `draft`)
    let v = c.get(&format!("/repos/{owner}/{repo}/issues/{number}"), &[]).await?;
    item(&v).ok_or_else(|| FetchError::Other("unexpected answer from GitHub".into()))
}

pub async fn search(c: &Conn<'_>, query: &str) -> Result<Vec<Item>, FetchError> {
    let limit = SEARCH_LIMIT.to_string();
    let v = c.get("/search/issues", &[("q", query), ("per_page", &limit)]).await?;
    Ok(v.get("items").and_then(Value::as_array).into_iter().flatten().filter_map(item).collect())
}

pub async fn check(c: &Conn<'_>) -> Result<String, FetchError> {
    if c.is_anonymous() {
        let v = c.get("/rate_limit", &[]).await?;
        let left = v.pointer("/resources/core/remaining").and_then(Value::as_i64).unwrap_or_default();
        return Ok(format!("anonymous ({left} requests left this hour)"));
    }
    let v = c.get("/user", &[]).await?;
    Ok(str_at(&v, &["login"]).unwrap_or("?").to_string())
}

/// An issue or PR as the issues and search endpoints return it.
pub fn item(v: &Value) -> Option<Item> {
    let url = str_at(v, &["html_url"])?.to_string();
    let (owner, repo, number) = parse_url(&url)?;
    let pr = v.get("pull_request").filter(|p| p.is_object());
    let open = str_at(v, &["state"]) == Some("open");
    let merged = pr.and_then(|p| p.get("merged_at")).is_some_and(|m| !m.is_null());
    let draft = v.get("draft").and_then(Value::as_bool).unwrap_or(false);
    let (state, status) = match (open, pr.is_some()) {
        (true, true) if draft => ("draft", RefStatus::Active),
        (true, _) => ("open", RefStatus::Open),
        (false, true) if merged => ("merged", RefStatus::Closed),
        (false, _) => ("closed", RefStatus::Closed),
    };
    let labels: Vec<String> = v
        .get("labels")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|l| str_at(l, &["name"]).map(str::to_ascii_lowercase))
        .collect();
    let node_kind = if labels.iter().any(|l| l.contains("bug")) {
        NodeKind::Bug
    } else if labels.iter().any(|l| l.contains("enhancement") || l.contains("feature")) {
        NodeKind::Feature
    } else {
        NodeKind::Task
    };
    Some(Item {
        ref_kind: if pr.is_some() { RefKind::GithubPr } else { RefKind::GithubIssue },
        key: format!("{owner}/{repo}#{number}"),
        url,
        title: str_at(v, &["title"]).unwrap_or_default().to_string(),
        state: state.into(),
        status,
        assignee: str_at(v, &["assignee", "login"]).map(str::to_string),
        node_kind,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn issue(extra: Value) -> Value {
        let mut v = json!({
            "html_url": "https://github.com/o/r/issues/7", "number": 7, "title": "Crash", "state": "open",
            "labels": [{"name": "Bug"}], "assignee": {"login": "alice"}
        });
        v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        v
    }

    #[test]
    fn issues_and_prs() {
        let i = item(&issue(json!({}))).unwrap();
        assert_eq!(
            (i.ref_kind, i.key.as_str(), i.state.as_str(), i.status, i.node_kind, i.assignee.as_deref()),
            (RefKind::GithubIssue, "o/r#7", "open", RefStatus::Open, NodeKind::Bug, Some("alice"))
        );
        let closed = item(&issue(json!({"state": "closed", "labels": [{"name": "enhancement"}]}))).unwrap();
        assert_eq!((closed.state.as_str(), closed.status, closed.node_kind), ("closed", RefStatus::Closed, NodeKind::Feature));

        let pr = |extra: Value| {
            let mut v = issue(json!({"html_url": "https://github.com/o/r/pull/8", "labels": []}));
            v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            let i = item(&v).unwrap();
            (i.ref_kind, i.state, i.status, i.node_kind)
        };
        let p = |s: &str| s.to_string();
        assert_eq!(pr(json!({"pull_request": {"merged_at": null}})), (RefKind::GithubPr, p("open"), RefStatus::Open, NodeKind::Task));
        assert_eq!(pr(json!({"pull_request": {"merged_at": null}, "draft": true})).2, RefStatus::Active);
        assert_eq!(pr(json!({"state": "closed", "pull_request": {"merged_at": "2026-01-01T00:00:00Z"}})).1, "merged");
        assert_eq!(pr(json!({"state": "closed", "pull_request": {"merged_at": null}})).1, "closed");
    }

    #[test]
    fn urls() {
        assert_eq!(parse_url("https://ghe.example.com/a/b/pull/3?x#y"), Some(("a".into(), "b".into(), 3)));
        assert_eq!(parse_url("https://github.com/a/b/issues/x"), None);
        assert_eq!(parse_url("https://github.com/a/b"), None);
    }
}
