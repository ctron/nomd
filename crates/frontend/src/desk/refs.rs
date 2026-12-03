//! Reference chips and the reference editor.

use super::state::DeskState;
use crate::api;
use leptos::{prelude::*, task::spawn_local};
use nomd_common::api::{Ref, RefKind};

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
    view! {
        // the URL was validated to be http(s) by the server
        <a class=class href=r.url target="_blank" rel="noopener noreferrer" title=title>
            <span class="ref-kind">{label(r.kind)}</span>
            {r.key}
        </a>
    }
    .into_any()
}

/// The references of a node, as shown on its card.
#[component]
pub fn RefChips(state: DeskState, node_id: i64) -> impl IntoView {
    move || {
        let refs = state.refs_of(node_id);
        (!refs.is_empty()).then(|| {
            view! {
                <div class="ref-chips">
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

    view! {
        <div class="ref-editor">
            <span class="field-label">"References"</span>
            <ul>
                {move || {
                    state
                        .refs_of(node_id)
                        .into_iter()
                        .map(|r| {
                            let id = r.id;
                            view! {
                                <li>
                                    <RefChip r />
                                    <button
                                        type="button"
                                        class="link small"
                                        title="Remove reference"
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
                    placeholder="Paste a GitHub / JIRA link or owner/repo#123"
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
        </div>
    }
}
