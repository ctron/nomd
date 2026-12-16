//! Reference chips and the reference editor.

use super::state::DeskState;
use crate::api;
use leptos::{prelude::*, task::spawn_local};
use nomd_common::api::{CiStatus, NodeStatus, Ref, RefKind, RefStatus, all_refs_closed};

/// Text for a PR's CI status.
pub(super) fn ci_label(ci: CiStatus) -> &'static str {
    match ci {
        CiStatus::Success => "CI passed",
        CiStatus::Pending => "CI running",
        CiStatus::Ready => "CI passed · Ready to merge",
        CiStatus::NeedsUpdate => "Branch needs updating",
        CiStatus::Failure => "CI failed",
    }
}

fn label(kind: RefKind) -> &'static str {
    match kind {
        RefKind::GithubIssue => "issue",
        RefKind::GithubPr => "PR",
        RefKind::Jira => "jira",
        RefKind::Url => "link",
        RefKind::Card => "card",
    }
}

#[component]
pub fn RefChip(r: Ref) -> impl IntoView {
    let class = format!("ref-chip ref-{}", r.kind);
    let title = r.title.clone().unwrap_or_else(|| r.url.clone());
    if r.kind == RefKind::Card {
        // another card: opens in nomd (`/node/<id>` finds its desk)
        let text = r.title.clone().unwrap_or_else(|| r.key.clone());
        return view! {
            <a class=class href=r.url title=format!("{} {}", r.key, title)>
                <span class="ref-kind">{label(r.kind)}</span>
                {text}
            </a>
        }
        .into_any();
    }
    let tooltip = tooltip(&r);
    let class = r.ci.map_or_else(|| class.clone(), |ci| format!("{class} ref-pr-{}", ci.as_str()));
    let class = match &r.fetch_error {
        Some(_) => format!("{class} ref-failed"),
        None => class,
    };
    let state = r.state.clone().map(|s| {
        let status = r.status.unwrap_or_default();
        view! { <span class=format!("ref-state ref-state-{}", status.as_str())>{s}</span> }
    });
    view! {
        // the URL was validated to be http(s) by the server
        <a class=class href=r.url target="_blank" rel="noopener noreferrer" title=tooltip.clone() aria-label=tooltip>
            <span class="ref-kind">{label(r.kind)}</span>
            <span class="ref-key">{r.key}</span>
            {state}
        </a>
    }
    .into_any()
}

/// Title, state, assignee and what went wrong, for a chip's tooltip.
fn tooltip(r: &Ref) -> String {
    let mut lines = vec![match &r.title {
        Some(t) => format!("{}: {t}", r.key),
        None => r.url.clone(),
    }];
    if let Some(s) = &r.state {
        lines.push(match &r.assignee {
            Some(a) => format!("{s} · {a}"),
            None => s.clone(),
        });
    }
    if let Some(ci) = r.ci {
        lines.push(ci_label(ci).into());
    }
    if r.kind == RefKind::GithubPr && r.ci.is_none() && r.status != Some(RefStatus::Closed) {
        lines.push("No CI status reported".into());
    }
    if let Some(e) = &r.fetch_error {
        lines.push(format!("⚠ {e}"));
    }
    lines.join("\n")
}

/// The card isn't done, but everything it references on GitHub/JIRA is closed.
pub fn done_hint(state: DeskState, node_id: i64) -> bool {
    let open = state.node(node_id).is_some_and(|n| n.with(|n| n.status != NodeStatus::Done));
    open && state.refs.with(|m| all_refs_closed(m.values().filter(|r| r.node_id == node_id)))
}

/// The references of a node, as shown on its card.
#[component]
pub fn RefChips(state: DeskState, node_id: i64) -> impl IntoView {
    move || {
        let refs = state.refs_of(node_id);
        let hint = done_hint(state, node_id);
        (!refs.is_empty()).then(|| {
            view! {
                <div class="ref-chips">
                    {hint.then(|| view! {
                        <span class="ref-chip ref-all-closed" title="Everything this card references is closed: done?">"✓"</span>
                    })}
                    {refs.into_iter().map(|r| view! { <RefChip r /> }).collect_view()}
                </div>
            }
        })
    }
}

/// List with remove buttons and an input to add references (inspector).
#[component]
pub fn RefEditor(state: DeskState, node_id: i64) -> impl IntoView {
    let input = RwSignal::new(String::new());
    let busy = RwSignal::new(false);

    let add = move || {
        let url = input.get_untracked();
        if url.trim().is_empty() {
            return;
        }
        busy.set(true);
        spawn_local(async move {
            match api::create_ref(node_id, url).await {
                Ok(r) => {
                    state.upsert_ref(r);
                    input.set(String::new());
                }
                Err(e) => state.show_error(e.to_string()),
            }
            busy.set(false);
        });
    };
    let remove = move |id: i64| {
        spawn_local(async move {
            match api::delete_ref(id).await {
                Ok(()) => state.remove_ref(id),
                Err(e) => state.show_error(e.to_string()),
            }
        });
    };

    let refreshing = RwSignal::new(false);
    let refresh = move |_| {
        refreshing.set(true);
        spawn_local(async move {
            match api::refresh_refs(node_id).await {
                Ok(refs) => refs.into_iter().for_each(|r| state.upsert_ref(r)),
                Err(e) => state.show_error(e.to_string()),
            }
            refreshing.set(false);
        });
    };
    let any_remote = move || state.refs.with(|m| m.values().any(|r| r.node_id == node_id && r.kind.is_remote()));

    view! {
        <div class="ref-editor">
            <div class="field-head">
                <span class="field-label">"Links"</span>
                <Show when=any_remote>
                    <button type="button" class="link small" title="Refresh link status"
                        disabled=move || refreshing.get() on:click=refresh>
                        {move || if refreshing.get() { "refreshing…" } else { "↻ refresh" }}
                    </button>
                </Show>
            </div>
            <ul>
                {move || {
                    state
                        .refs_of(node_id)
                        .into_iter()
                        .map(|r| {
                            let id = r.id;
                            let title = r.title.clone().filter(|_| r.kind.is_remote());
                            let error = r.fetch_error.clone();
                            view! {
                                <li>
                                    <span class="ref-line">
                                        <RefChip r />
                                        {title.map(|t| { let tip = t.clone(); view! { <span class="ref-title" title=tip>{t}</span> } })}
                                        {error.map(|e| view! { <span class="ref-error" title=e>"⚠"</span> })}
                                    </span>
                                    <button
                                        type="button"
                                        class="link small"
                                        title="Remove link"
                                        on:click=move |_| remove(id)
                                    >
                                        "×"
                                    </button>
                                </li>
                            }
                        })
                        .collect_view()
                }}
            </ul>
            <div class="row">
                <input
                    type="text"
                    placeholder="Paste a link"
                    aria-label="Link URL or card ID"
                    aria-describedby=format!("link-help-{node_id}")
                    prop:value=input
                    on:input=move |ev| input.set(event_target_value(&ev))
                    on:keydown=move |ev| {
                        if ev.key() == "Enter" {
                            // do not submit the node form
                            ev.prevent_default();
                            add();
                        }
                    }
                />
                <button
                    type="button"
                    disabled=move || busy.get() || input.with(|i| i.trim().is_empty())
                    on:click=move |_| add()
                >
                    "Add"
                </button>
            </div>
            <small id=format!("link-help-{node_id}")>
                "Use any HTTP or HTTPS URL, or link to a card with #123. Supported URLs, such as GitHub pull requests and issues or Jira tickets, can show extra details like status and CI results."
            </small>
        </div>
    }
}
