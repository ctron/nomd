use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd, html};

/// Render untrusted agent text for use with `inner_html`.
pub fn render(text: &str, allow_links: bool) -> String {
    let options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let mut links = Vec::new();
    let events = Parser::new_ext(text, options).filter_map(|event| match event {
        Event::Html(text) | Event::InlineHtml(text) => Some(Event::Text(text)),
        Event::SoftBreak => Some(Event::HardBreak),
        // Keep image descriptions without fetching URLs from the agent's output.
        Event::Start(Tag::Image { .. }) | Event::End(TagEnd::Image) => None,
        Event::Start(Tag::Link { ref dest_url, .. }) => {
            let keep = allow_links && links.is_empty() && web_link(dest_url);
            links.push(keep);
            keep.then_some(event)
        }
        Event::End(TagEnd::Link) => links.pop().unwrap_or(false).then_some(event),
        _ => Some(event),
    });
    let mut output = String::new();
    html::push_html(&mut output, events);
    output
}

fn web_link(url: &str) -> bool {
    url.split_once(':').is_some_and(|(scheme, _)| {
        ["https", "http", "mailto"]
            .iter()
            .any(|allowed| scheme.eq_ignore_ascii_case(allowed))
    })
}

#[test]
fn formats_markdown_in_details_and_previews() {
    let text = "# Recap\n\n- **Fixed** `thing`\n- [Details](https://example.com)\n\n```\nrun\n```";
    let details = render(text, true);
    assert!(details.contains("<h1>Recap</h1>"));
    assert!(details.contains("<ul>\n<li><strong>Fixed</strong> <code>thing</code></li>"));
    assert!(details.contains(r#"<a href="https://example.com">Details</a>"#));
    assert!(details.contains("<pre><code>run\n</code></pre>"));
    assert!(render(text, false).contains("<li>Details</li>"));
}

#[test]
fn escapes_html_and_keeps_labels_for_blocked_urls() {
    let text = concat!(
        "<script>alert(1)</script>\n\n",
        "Text <img src=x onerror=alert(1)> [click](jav&#x61;script:alert(1)) ",
        "![alt](https://example.com/pixel)",
    );
    let output = render(text, true);
    assert!(output.contains("&lt;script&gt;"));
    assert!(output.contains("&lt;img"));
    assert!(output.contains("click alt"));
    assert!(!output.contains("href="));
    assert!(!output.contains("<img"));
}
