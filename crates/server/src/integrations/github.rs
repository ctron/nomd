//! GitHub API (github.com and GitHub Enterprise).

use super::{Conn, FetchError, Item, SEARCH_LIMIT, str_at};
use nomd_common::api::{CiStatus, NodeKind, RefKind, RefStatus};
use serde_json::{Value, json};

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
    let mut item = item(&v).ok_or_else(|| FetchError::Other("unexpected answer from GitHub".into()))?;
    if item.ref_kind == RefKind::GithubPr && item.status != RefStatus::Closed {
        // a token may see the PR but not its checks: then there is no CI status
        item.ci = match ci(c, owner, repo, number).await {
            Ok(ci) => {
                if ci == Some(CiStatus::MergeQueued) {
                    item.status = RefStatus::Active;
                }
                ci
            }
            Err(e @ FetchError::RateLimited(_)) => return Err(e),
            Err(_) => None,
        };
    }
    Ok(item)
}

/// Merge queue membership, or the combined checks and statuses of the PR head.
async fn ci(c: &Conn<'_>, owner: &str, repo: &str, number: u64) -> Result<Option<CiStatus>, FetchError> {
    if !c.is_anonymous() {
        let queue = c.github_graphql(&json!({
            "query": "query($owner: String!, $repo: String!, $number: Int!) { repository(owner: $owner, name: $repo) { pullRequest(number: $number) { isInMergeQueue } } }",
            "variables": {"owner": owner, "repo": repo, "number": number},
        })).await;
        match queue {
            Ok(value) if value.pointer("/data/repository/pullRequest/isInMergeQueue").and_then(Value::as_bool) == Some(true) => {
                return Ok(Some(CiStatus::MergeQueued));
            }
            Err(e @ FetchError::RateLimited(_)) => return Err(e),
            _ => {}
        }
    }
    let pr = c.get(&format!("/repos/{owner}/{repo}/pulls/{number}"), &[]).await?;
    let Some(sha) = str_at(&pr, &["head", "sha"]) else { return Ok(None) };
    let runs = c.get(&format!("/repos/{owner}/{repo}/commits/{sha}/check-runs"), &[("per_page", "100")]).await?;
    let statuses = c.get(&format!("/repos/{owner}/{repo}/commits/{sha}/status"), &[]).await?;
    Ok(pr_status(&pr, combine_ci(&runs, &statuses)))
}

fn pr_status(pr: &Value, ci: Option<CiStatus>) -> Option<CiStatus> {
    match (ci, str_at(pr, &["mergeable_state"]), pr.get("mergeable").and_then(Value::as_bool)) {
        (Some(CiStatus::Failure | CiStatus::Pending), _, _) => ci,
        (_, Some("behind" | "dirty"), _) | (_, _, Some(false)) => Some(CiStatus::NeedsUpdate),
        (Some(CiStatus::Success), Some("clean"), Some(true)) => Some(CiStatus::Ready),
        _ => ci,
    }
}

/// Failure wins over pending, pending over success; nothing reported: none.
pub fn combine_ci(runs: &Value, statuses: &Value) -> Option<CiStatus> {
    let list = |v: &Value, key: &str| v.get(key).and_then(Value::as_array).cloned().unwrap_or_default();
    let from_runs = list(runs, "check_runs").into_iter().map(|r| {
        if str_at(&r, &["status"]) != Some("completed") {
            return CiStatus::Pending;
        }
        match str_at(&r, &["conclusion"]) {
            Some("failure" | "timed_out" | "cancelled" | "action_required" | "startup_failure") => CiStatus::Failure,
            // success, neutral, skipped, stale
            _ => CiStatus::Success,
        }
    });
    let from_statuses = list(statuses, "statuses").into_iter().map(|s| match str_at(&s, &["state"]) {
        Some("success") => CiStatus::Success,
        Some("failure" | "error") => CiStatus::Failure,
        _ => CiStatus::Pending,
    });
    from_runs.chain(from_statuses).max_by_key(|s| match s {
        CiStatus::Failure => 2,
        CiStatus::Pending => 1,
        _ => 0,
    })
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
        ci: None,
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
    fn pr_badge_status() {
        let clean = json!({"mergeable": true, "mergeable_state": "clean"});
        let blocked = json!({"mergeable": true, "mergeable_state": "blocked"});
        let behind = json!({"mergeable": true, "mergeable_state": "behind"});
        let conflict = json!({"mergeable": false});
        let unknown = json!({"mergeable": null});
        use CiStatus::*;
        assert_eq!(pr_status(&clean, Some(Success)), Some(Ready));
        assert_eq!(pr_status(&blocked, Some(Success)), Some(Success));
        assert_eq!(pr_status(&unknown, Some(Success)), Some(Success));
        assert_eq!(pr_status(&behind, Some(Success)), Some(NeedsUpdate));
        assert_eq!(pr_status(&conflict, None), Some(NeedsUpdate));
        assert_eq!(pr_status(&behind, Some(Failure)), Some(Failure));
        assert_eq!(pr_status(&behind, Some(Pending)), Some(Pending));
        assert_eq!(pr_status(&clean, None), None);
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
    fn ci() {
        let run = |status: &str, conclusion: Value| json!({"status": status, "conclusion": conclusion});
        let runs = |l: Vec<Value>| json!({"total_count": l.len(), "check_runs": l});
        let statuses = |l: &[&str]| json!({"statuses": l.iter().map(|s| json!({"state": s})).collect::<Vec<_>>()});
        let ok = run("completed", json!("success"));
        assert_eq!(combine_ci(&runs(vec![]), &statuses(&[])), None);
        assert_eq!(combine_ci(&runs(vec![ok.clone(), run("completed", json!("skipped"))]), &statuses(&[])), Some(CiStatus::Success));
        assert_eq!(combine_ci(&runs(vec![ok.clone(), run("in_progress", Value::Null)]), &statuses(&["success"])), Some(CiStatus::Pending));
        assert_eq!(combine_ci(&runs(vec![ok.clone()]), &statuses(&["pending"])), Some(CiStatus::Pending));
        assert_eq!(combine_ci(&runs(vec![run("queued", Value::Null)]), &statuses(&["error"])), Some(CiStatus::Failure));
        assert_eq!(combine_ci(&runs(vec![ok, run("completed", json!("timed_out"))]), &statuses(&[])), Some(CiStatus::Failure));
        assert_eq!(combine_ci(&json!({}), &statuses(&["success"])), Some(CiStatus::Success));
    }

    #[test]
    fn urls() {
        assert_eq!(parse_url("https://ghe.example.com/a/b/pull/3?x#y"), Some(("a".into(), "b".into(), 3)));
        assert_eq!(parse_url("https://github.com/a/b/issues/x"), None);
        assert_eq!(parse_url("https://github.com/a/b"), None);
    }
}
