//! JIRA REST API v2: Cloud (email + API token) and Server/Data Center
//! (personal access token), or anonymous.

use super::{Conn, FetchError, Item, SEARCH_LIMIT, str_at};
use nomd_common::api::{NodeKind, RefKind, RefStatus};
use serde_json::{Value, json};

const FIELDS: [&str; 4] = ["summary", "status", "assignee", "issuetype"];

pub async fn fetch(c: &Conn<'_>, key: &str) -> Result<Item, FetchError> {
    if !nomd_common::refs::is_jira_key(key) {
        return Err(FetchError::Other(format!("{key:?} is not an issue key")));
    }
    let v = c.get(&format!("/rest/api/2/issue/{key}"), &[("fields", &FIELDS.join(","))]).await?;
    item(c.base_url(), &v).ok_or_else(|| FetchError::Other("unexpected answer from JIRA".into()))
}

pub async fn search(c: &Conn<'_>, jql: &str) -> Result<Vec<Item>, FetchError> {
    let body = json!({"jql": jql, "maxResults": SEARCH_LIMIT, "fields": FIELDS});
    // Cloud removed `/search` in favour of `/search/jql`; Server/DC only has `/search`.
    // Cloud behind a custom domain isn't recognised by its host, but answers 410 Gone.
    const OLD: &str = "/rest/api/2/search";
    const NEW: &str = "/rest/api/2/search/jql";
    let v = if uses_cloud_search(&c.model.host, &c.model.api_url) {
        c.post(NEW, &body).await?
    } else {
        match c.post(OLD, &body).await {
            Err(FetchError::Gone(_)) => c.post(NEW, &body).await?,
            r => r?,
        }
    };
    Ok(v.get("issues")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|i| item(c.base_url(), i))
        .collect())
}

pub async fn check(c: &Conn<'_>) -> Result<String, FetchError> {
    if c.is_anonymous() {
        let v = c.get("/rest/api/2/serverInfo", &[]).await?;
        return Ok(format!("anonymous ({})", str_at(&v, &["serverTitle"]).unwrap_or("JIRA")));
    }
    let v = c.get("/rest/api/2/myself", &[]).await?;
    Ok(str_at(&v, &["displayName"])
        .or_else(|| str_at(&v, &["emailAddress"]))
        .or_else(|| str_at(&v, &["name"]))
        .unwrap_or("?")
        .to_string())
}

pub fn is_cloud(host: &str) -> bool {
    host.ends_with(".atlassian.net") || host.ends_with(".jira.com")
}

fn uses_cloud_search(host: &str, api_url: &str) -> bool {
    is_cloud(host) || api_url.starts_with("https://api.atlassian.com/ex/jira/")
}

pub fn item(base_url: &str, v: &Value) -> Option<Item> {
    let key = str_at(v, &["key"])?.to_string();
    let status = match str_at(v, &["fields", "status", "statusCategory", "key"]) {
        Some("done") => RefStatus::Closed,
        Some("indeterminate") => RefStatus::Active,
        _ => RefStatus::Open,
    };
    let issue_type = str_at(v, &["fields", "issuetype", "name"]).unwrap_or_default().to_ascii_lowercase();
    let node_kind = if issue_type.contains("bug") {
        NodeKind::Bug
    } else if ["story", "feature", "epic", "enhancement"].iter().any(|t| issue_type.contains(t)) {
        NodeKind::Feature
    } else {
        NodeKind::Task
    };
    Some(Item {
        ref_kind: RefKind::Jira,
        url: format!("{base_url}/browse/{key}"),
        title: str_at(v, &["fields", "summary"]).unwrap_or_default().to_string(),
        state: str_at(v, &["fields", "status", "name"]).unwrap_or("?").to_string(),
        status,
        assignee: str_at(v, &["fields", "assignee", "displayName"]).map(str::to_string),
        node_kind,
        key,
        ci: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn issue(category: &str, issue_type: &str) -> Item {
        let v = json!({"key": "PROJ-1", "fields": {
            "summary": "Do it", "issuetype": {"name": issue_type},
            "status": {"name": "In Review", "statusCategory": {"key": category}},
            "assignee": {"displayName": "Jane Doe"}
        }});
        item("https://example.com/jira", &v).unwrap()
    }

    #[test]
    fn cloud_search_routing() {
        assert!(uses_cloud_search("acme.atlassian.net", "https://acme.atlassian.net"));
        assert!(uses_cloud_search("issues.example.com", "https://api.atlassian.com/ex/jira/cloud-id"));
        assert!(!uses_cloud_search("issues.example.com", "https://issues.example.com/jira"));
        assert!(!uses_cloud_search("issues.example.com", "https://api.atlassian.com.example.com/ex/jira/cloud-id"));
    }

    #[test]
    fn mapping() {
        let i = issue("indeterminate", "Story");
        assert_eq!(
            (i.url.as_str(), i.state.as_str(), i.status, i.node_kind, i.assignee.as_deref()),
            ("https://example.com/jira/browse/PROJ-1", "In Review", RefStatus::Active, NodeKind::Feature, Some("Jane Doe"))
        );
        assert_eq!((issue("new", "Bug").status, issue("new", "Bug").node_kind), (RefStatus::Open, NodeKind::Bug));
        assert_eq!((issue("done", "Task").status, issue("done", "Task").node_kind), (RefStatus::Closed, NodeKind::Task));
        assert!(is_cloud("acme.atlassian.net") && !is_cloud("issues.example.com"));
    }
}
