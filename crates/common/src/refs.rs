//! Recognizing references to GitHub issues/PRs, JIRA issues and plain links.

use crate::api::RefKind;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedRef {
    pub kind: RefKind,
    /// Short display form: `owner/repo#12`, `PROJ-123`, or host/path for links.
    pub key: String,
    /// Normalized URL (always http/https).
    pub url: String,
}

/// Parse user input: a URL, the short form `owner/repo#123` for GitHub, or
/// `#123` for another nomd card.
pub fn parse(input: &str) -> Result<ParsedRef, String> {
    let input = input.trim();
    if input.is_empty() {
        return Err("empty reference".into());
    }
    if let Some(id) = card_id(input) {
        return Ok(card(id));
    }
    if let Some(r) = parse_github_short(input) {
        return Ok(r);
    }

    let (scheme, rest) = input
        .split_once("://")
        .ok_or_else(|| "expected a http(s) URL or owner/repo#123".to_string())?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return Err("only http and https links are supported".into());
    }
    if input.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("a link must not contain whitespace".into());
    }
    let (host, path_query) = match rest.find(['/', '?', '#']) {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    if host.is_empty() || host.contains('@') {
        return Err("invalid host".into());
    }
    let host_l = host.to_ascii_lowercase();
    let url = format!("{scheme}://{host_l}{path_query}");
    let path = path_query.split(['?', '#']).next().unwrap_or("");
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();

    if (host_l == "github.com" || host_l == "www.github.com")
        && let [owner, repo, kind @ ("issues" | "pull"), number, ..] = segments.as_slice()
        && number.parse::<u64>().is_ok()
    {
        let (kind, path) = if *kind == "pull" {
            (RefKind::GithubPr, "pull")
        } else {
            (RefKind::GithubIssue, "issues")
        };
        return Ok(ParsedRef {
            kind,
            key: format!("{owner}/{repo}#{number}"),
            url: format!("https://github.com/{owner}/{repo}/{path}/{number}"),
        });
    }

    // JIRA: [/context]/browse/KEY-123 or ...?selectedIssue=KEY-123
    let browse = segments.windows(2).position(|w| w[0] == "browse" && is_jira_key(w[1]));
    let jira = browse.map(|i| (segments[1 + i].to_string(), &segments[..i])).or_else(|| {
        path_query
            .split(['?', '&'])
            .find_map(|kv| kv.strip_prefix("selectedIssue="))
            .filter(|k| is_jira_key(k))
            .map(|k| (k.to_string(), &[][..]))
    });
    if let Some((key, context)) = jira {
        let context: String = context.iter().map(|s| format!("/{s}")).collect();
        return Ok(ParsedRef {
            kind: RefKind::Jira,
            url: format!("{scheme}://{host_l}{context}/browse/{key}"),
            key,
        });
    }

    let mut key = format!("{host_l}{path}");
    if key.ends_with('/') {
        key.pop();
    }
    if key.chars().count() > 60 {
        key = key.chars().take(59).collect::<String>() + "…";
    }
    Ok(ParsedRef { kind: RefKind::Url, key, url })
}

/// `#123`: the id of a card.
pub fn card_id(input: &str) -> Option<i64> {
    let id = input.strip_prefix('#')?;
    (!id.is_empty() && id.len() <= 18 && id.bytes().all(|b| b.is_ascii_digit()))
        .then(|| id.parse().ok())
        .flatten()
}

/// A reference to another card; `/node/<id>` finds it on whatever desk it is.
pub fn card(id: i64) -> ParsedRef {
    ParsedRef { kind: RefKind::Card, key: format!("#{id}"), url: format!("/node/{id}") }
}

fn parse_github_short(input: &str) -> Option<ParsedRef> {
    let (repo_path, number) = input.split_once('#')?;
    let (owner, repo) = repo_path.split_once('/')?;
    let valid = |s: &str| {
        !s.is_empty()
            && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    if !valid(owner) || !valid(repo) || number.parse::<u64>().is_err() {
        return None;
    }
    // without a URL we cannot tell issues from PRs; GitHub redirects /issues/N to a PR
    Some(ParsedRef {
        kind: RefKind::GithubIssue,
        key: format!("{owner}/{repo}#{number}"),
        url: format!("https://github.com/{owner}/{repo}/issues/{number}"),
    })
}

/// `PROJ-123`
pub fn is_jira_key(s: &str) -> bool {
    let Some((project, number)) = s.split_once('-') else { return false };
    project.len() >= 2
        && project.chars().next().is_some_and(|c| c.is_ascii_uppercase())
        && project.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        && !number.is_empty()
        && number.chars().all(|c| c.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> ParsedRef {
        parse(s).unwrap()
    }

    #[test]
    fn cards() {
        let r = p(" #42 ");
        assert_eq!((r.kind, r.key.as_str(), r.url.as_str()), (RefKind::Card, "#42", "/node/42"));
        assert!(parse("#").is_err());
        assert!(parse("#4x").is_err());
        assert_eq!(p("owner/repo#4").kind, RefKind::GithubIssue);
    }

    #[test]
    fn github() {
        let r = p("https://github.com/leptos-rs/leptos/pull/4123/files?diff=split");
        assert_eq!(r.kind, RefKind::GithubPr);
        assert_eq!(r.key, "leptos-rs/leptos#4123");
        assert_eq!(r.url, "https://github.com/leptos-rs/leptos/pull/4123");

        let r = p("https://github.com/actix/actix-web/issues/12#issuecomment-1");
        assert_eq!((r.kind, r.key.as_str()), (RefKind::GithubIssue, "actix/actix-web#12"));

        let r = p("SeaQL/sea-orm#99");
        assert_eq!(r.kind, RefKind::GithubIssue);
        assert_eq!(r.url, "https://github.com/SeaQL/sea-orm/issues/99");

        // not an issue page
        assert_eq!(p("https://github.com/actix/actix-web").kind, RefKind::Url);
    }

    #[test]
    fn jira() {
        let r = p("https://issues.example.com/browse/PROJ-123");
        assert_eq!((r.kind, r.key.as_str()), (RefKind::Jira, "PROJ-123"));
        let r = p("https://example.atlassian.net/jira/software/projects/AB/boards/1?selectedIssue=AB2-77");
        assert_eq!((r.kind, r.key.as_str()), (RefKind::Jira, "AB2-77"));
        assert_eq!(r.url, "https://example.atlassian.net/browse/AB2-77");
        assert_eq!(p("https://x.com/browse/proj-1").kind, RefKind::Url);
        // a JIRA under a context path keeps it
        assert_eq!(p("https://issues.apache.org/jira/browse/KAFKA-1?x=1").url, "https://issues.apache.org/jira/browse/KAFKA-1");
    }

    #[test]
    fn links_and_rejects() {
        let r = p("HTTPS://Docs.RS/sea-orm/latest/");
        assert_eq!((r.kind, r.key.as_str()), (RefKind::Url, "docs.rs/sea-orm/latest"));
        assert_eq!(r.url, "https://docs.rs/sea-orm/latest/");
        assert!(parse("javascript:alert(1)").is_err());
        assert!(parse("ftp://example.com/x").is_err());
        assert!(parse("https://user@evil.com/").is_err());
        assert!(parse("https://a.com/x y").is_err());
        assert!(parse("").is_err());
    }
}
