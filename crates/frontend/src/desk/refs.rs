//! Reference chips and the reference editor.

use super::state::DeskState;
use crate::{api, pages::GithubIcon};
use leptos::{ev, html, leptos_dom::helpers::TimeoutHandle, prelude::*, task::spawn_local};
use nomd_common::api::{CiStatus, Ref, RefKind, RefStatus};

/// Text for a PR's CI status.
pub(super) fn ci_label(ci: CiStatus) -> &'static str {
    match ci {
        CiStatus::Success => "CI passed",
        CiStatus::MergeQueued => "In merge queue",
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

/// The kind of a reference: an icon for GitHub and plain links, else its name.
fn kind_label(kind: RefKind) -> impl IntoView {
    view! {
        <span class="ref-kind">
            {match kind {
                RefKind::GithubPr | RefKind::GithubIssue => view! { <GithubIcon size=13 /> }.into_any(),
                RefKind::Url => view! {
                    <svg viewBox="0 0 16 16" fill="currentColor" aria-hidden="true">
                        <path d="m7.775 3.275 1.25-1.25a3.5 3.5 0 1 1 4.95 4.95l-2.5 2.5a3.5 3.5 0 0 1-4.95 0 .751.751 0 0 1 .018-1.042.751.751 0 0 1 1.042-.018 1.998 1.998 0 0 0 2.83 0l2.5-2.5a2.002 2.002 0 0 0-2.83-2.83l-1.25 1.25a.751.751 0 0 1-1.042-.018.751.751 0 0 1-.018-1.042Zm-4.69 9.64a1.998 1.998 0 0 0 2.83 0l1.25-1.25a.751.751 0 0 1 1.042.018.751.751 0 0 1 .018 1.042l-1.25 1.25a3.5 3.5 0 1 1-4.95-4.95l2.5-2.5a3.5 3.5 0 0 1 4.95 0 .751.751 0 0 1-.018 1.042.751.751 0 0 1-1.042.018 1.998 1.998 0 0 0-2.83 0l-2.5 2.5a1.998 1.998 0 0 0 0 2.83Z" />
                    </svg>
                }
                    .into_any(),
                RefKind::Jira | RefKind::Card => label(kind).into_any(),
            }}
        </span>
    }
}

fn state_pill(r: &Ref) -> Option<impl IntoView + use<>> {
    let status = r.status.unwrap_or_default();
    r.state.clone().map(|s| view! { <span class=format!("ref-state ref-state-{}", status.as_str())>{s}</span> })
}

#[component]
pub fn RefChip(r: Ref) -> impl IntoView {
    let mut class = format!("ref-chip ref-{}", r.kind);
    if let Some(ci) = r.ci {
        class.push_str(&format!(" ref-pr-{}", ci.as_str()));
    }
    if r.fetch_error.is_some() {
        class.push_str(" ref-failed");
    }
    let card = r.kind == RefKind::Card;
    let text = match &r.title {
        Some(t) if card => t.clone(),
        _ => r.key.clone(),
    };

    let chip = NodeRef::<html::A>::new();
    let open = RwSignal::new(false);
    let timer = StoredValue::new(None::<TimeoutHandle>);
    let cancel = move || {
        if let Some(t) = timer.try_update_value(Option::take).flatten() {
            t.clear();
        }
    };
    let show_soon = move || {
        cancel();
        let delay = std::time::Duration::from_millis(300);
        timer.set_value(set_timeout_with_handle(move || { open.try_set(true); }, delay).ok());
    };
    let hide = move || {
        cancel();
        if open.get_untracked() {
            open.set(false);
        }
    };
    let escape = window_event_listener(ev::keydown, move |ev| {
        if ev.key() == "Escape" {
            hide();
        }
    });
    on_cleanup(move || {
        cancel();
        escape.remove();
    });

    let name = format!("{}: {}", label(r.kind), tooltip(&r));
    let kind = r.kind;
    let state = state_pill(&r);
    view! {
        // the URL was validated to be http(s) by the server; another card
        // opens in nomd (`/node/<id>` finds its desk)
        <a
            node_ref=chip
            class=class
            href=r.url.clone()
            target=(!card).then_some("_blank")
            rel=(!card).then_some("noopener noreferrer")
            // empty: keeps the tooltip of the card away from the popover
            title=""
            aria-label=name
            on:pointerenter=move |ev| if ev.pointer_type() == "mouse" { show_soon() }
            on:pointerleave=move |_| hide()
            on:pointerdown=move |_| hide()
            on:wheel=move |_| hide()
            on:focus=move |_| {
                if chip.get_untracked().is_some_and(|c| c.matches(":focus-visible").unwrap_or(false)) {
                    show_soon();
                }
            }
            on:blur=move |_| hide()
        >
            {kind_label(kind)}
            <span class="ref-key">{text}</span>
            {state}
        </a>
        {move || open.get().then(|| view! { <RefPopover r=r.clone() chip /> })}
    }
}

/// The details of a reference, next to its chip. Screen readers get them as
/// the label of the chip.
#[component]
fn RefPopover(r: Ref, chip: NodeRef<html::A>) -> impl IntoView {
    let popover = NodeRef::<html::Div>::new();
    Effect::new(move |_| {
        let (Some(el), Some(chip)) = (popover.get(), chip.get_untracked()) else { return };
        if el.show_popover().is_err() {
            return;
        }
        // below the chip, or above it when there is no room
        const GAP: f64 = 6.0;
        const MARGIN: f64 = 8.0;
        let size = |v: Result<wasm_bindgen::JsValue, _>| v.ok().and_then(|v| v.as_f64()).unwrap_or_default();
        let (width, height) = (size(window().inner_width()), size(window().inner_height()));
        let (at, own) = (chip.get_bounding_client_rect(), el.get_bounding_client_rect());
        let left = at.left().min(width - own.width() - MARGIN).max(MARGIN);
        let below = at.bottom() + GAP;
        let top = if below + own.height() + MARGIN > height { (at.top() - GAP - own.height()).max(MARGIN) } else { below };
        let _ = el.set_attribute("style", &format!("left: {left}px; top: {top}px"));
    });

    let pr_open = r.kind == RefKind::GithubPr && r.status != Some(RefStatus::Closed);
    let ci = match r.ci {
        Some(ci) => Some((format!("ref-popover-ci ci-{}", ci.as_str()), ci_label(ci))),
        None => pr_open.then(|| ("ref-popover-ci".into(), "No CI status reported")),
    };
    let address = (r.kind == RefKind::Url).then(|| r.url.clone());
    let state = state_pill(&r);
    view! {
        <div node_ref=popover class=format!("ref-popover ref-{}", r.kind) popover="manual" aria-hidden="true">
            <div class="ref-popover-head">
                {kind_label(r.kind)}
                <span>{match r.kind {
                    // the icon is the same for both
                    RefKind::GithubPr => format!("Pull request {}", r.key),
                    RefKind::GithubIssue => format!("Issue {}", r.key),
                    // the key is the shortened address
                    RefKind::Url => "Link".into(),
                    RefKind::Jira | RefKind::Card => r.key,
                }}</span>
                {state}
            </div>
            {r.title.map(|t| view! { <div class="ref-popover-title">{t}</div> })}
            {address.map(|a| view! { <div class="muted">{a}</div> })}
            {r.assignee.map(|a| view! { <div class="muted">{format!("Assigned to {a}")}</div> })}
            {ci.map(|(class, text)| view! { <div class=class>{text}</div> })}
            {r.fetch_error.map(|e| view! { <div class="ref-popover-error">{format!("⚠ {e}")}</div> })}
        </div>
    }
}

/// Title, state, assignee and what went wrong, for screen readers.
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
