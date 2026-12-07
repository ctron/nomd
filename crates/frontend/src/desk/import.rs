//! Import GitHub/JIRA issues as cards (a panel like the session inbox).

use super::{Viewport, state::DeskState};
use crate::api;
use leptos::{prelude::*, task::spawn_local};
use nomd_common::api::{ImportItem, ImportRequest, Integration};
use std::collections::BTreeSet;

#[component]
pub fn ImportPanel(state: DeskState, viewport: RwSignal<Viewport>, open: RwSignal<bool>) -> impl IntoView {
    let connections = LocalResource::new(api::integrations);
    let chosen = RwSignal::new(None::<i64>);
    let query = RwSignal::new(String::new());
    let results = RwSignal::new(None::<Vec<ImportItem>>);
    let picked = RwSignal::new(BTreeSet::<String>::new());
    let busy = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);

    let list = move || connections.get().and_then(Result::ok).unwrap_or_default();
    let current = move || -> Option<Integration> {
        let l = list();
        chosen.get().and_then(|id| l.iter().find(|i| i.id == id).cloned()).or_else(|| l.into_iter().next())
    };
    // a connection's default search, when it is chosen
    Effect::new(move |_| {
        let q = current().and_then(|i| i.default_query).unwrap_or_default();
        query.set(q);
        results.set(None);
    });

    let search = move || {
        let Some(i) = current() else { return };
        let q = query.get_untracked();
        busy.set(true);
        error.set(None);
        spawn_local(async move {
            // (the panel may have been closed meanwhile)
            match api::search_integration(i.id, &q).await {
                Ok(items) => {
                    // the ones not on a card yet are picked
                    picked.try_set(items.iter().filter(|i| i.on_desk.is_none()).map(|i| i.url.clone()).collect());
                    results.try_set(Some(items));
                }
                Err(e) => _ = error.try_set(Some(e.to_string())),
            }
            busy.try_set(false);
        });
    };

    let add = move |_| {
        let urls: Vec<String> = picked.get_untracked().into_iter().collect();
        if urls.is_empty() {
            return;
        }
        let v = viewport.get_untracked();
        let req = ImportRequest { urls, x: ((340.0 - v.px) / v.zoom).round(), y: ((140.0 - v.py) / v.zoom).round() };
        busy.set(true);
        error.set(None);
        spawn_local(async move {
            let result = api::import_cards(state.desk_id, req).await;
            busy.try_set(false);
            match result {
                Ok(imported) => {
                    let n = imported.nodes.len();
                    imported.nodes.into_iter().for_each(|n| state.upsert_node(n));
                    imported.refs.into_iter().for_each(|r| state.upsert_ref(r));
                    state.show_notice(match n {
                        0 => "Nothing new to add".to_string(),
                        1 => "Added 1 card".to_string(),
                        n => format!("Added {n} cards"),
                    });
                    // last: this disposes the panel and its signals
                    open.set(false);
                }
                Err(e) => _ = error.try_set(Some(e.to_string())),
            }
        });
    };

    view! {
        <aside class="inbox import-panel">
            <div class="inbox-head">
                <h3>"Import issues"</h3>
                <span class="spacer"></span>
                <button type="button" class="link" title="Close" on:click=move |_| open.set(false)>"×"</button>
            </div>
            <Suspense fallback=|| ()>
                {move || connections.get().map(|r| match r {
                    Err(e) => view! { <p class="error">{e.to_string()}</p> }.into_any(),
                    Ok(l) if l.is_empty() => view! {
                        <p class="muted">"No connections yet. Add GitHub or a JIRA in " <a href="/settings">"Settings"</a> "."</p>
                    }.into_any(),
                    Ok(l) => view! {
                        <form class="import-search" on:submit=move |ev| { ev.prevent_default(); search(); }>
                            <select
                                prop:value=move || current().map(|i| i.id.to_string()).unwrap_or_default()
                                on:change=move |ev| chosen.set(event_target_value(&ev).parse().ok())
                            >
                                {l.into_iter().map(|i| view! { <option value=i.id.to_string()>{i.name}</option> }).collect_view()}
                            </select>
                            <textarea
                                rows="2"
                                placeholder=move || match current().map(|i| i.kind) {
                                    Some(nomd_common::api::IntegrationKind::Jira) => "JQL (e.g. project = ABC AND statusCategory != Done), an issue key or link",
                                    _ => "GitHub search (e.g. repo:owner/repo is:open is:issue), owner/repo#12 or a link",
                                }
                                prop:value=query
                                on:input=move |ev| query.set(event_target_value(&ev))
                                on:keydown=move |ev| {
                                    if ev.key() == "Enter" && !ev.shift_key() {
                                        ev.prevent_default();
                                        search();
                                    }
                                }
                            ></textarea>
                            <button type="submit" disabled=move || busy.get() || query.with(|q| q.trim().is_empty())>"Search"</button>
                        </form>
                    }.into_any(),
                })}
            </Suspense>
            {move || error.get().map(|e| view! { <p class="error">{e}</p> })}
            {move || results.get().map(|items| {
                if items.is_empty() {
                    return view! { <p class="muted">"Nothing found."</p> }.into_any();
                }
                view! {
                    <ul class="import-results">
                        {items.into_iter().map(|i| {
                            let url = i.url.clone();
                            let url2 = url.clone();
                            let on = i.on_desk.clone();
                            let taken = on.is_some();
                            view! {
                                <li class:on-desk=taken>
                                    <label>
                                        <input
                                            type="checkbox"
                                            disabled=taken
                                            prop:checked=move || picked.with(|p| p.contains(&url))
                                            on:change=move |ev| {
                                                let checked = event_target_checked(&ev);
                                                picked.update(|p| { if checked { p.insert(url2.clone()); } else { p.remove(&url2); } });
                                            }
                                        />
                                        <span class="import-key">{i.key.clone()}</span>
                                        <span class=format!("ref-state ref-state-{}", i.status.as_str())>{i.state.clone()}</span>
                                        <span class="pill">{i.kind.as_str()}</span>
                                    </label>
                                    <div class="import-title">
                                        <a href=i.url.clone() target="_blank" rel="noopener noreferrer">{i.title.clone()}</a>
                                    </div>
                                    <div class="muted small">
                                        {i.assignee.clone()}
                                        {(i.assignee.is_some() && on.is_some()).then_some(" · ")}
                                        {on.map(|d| view! { "on " <a href=format!("/desk/{}", d.id)>{d.name}</a> })}
                                    </div>
                                </li>
                            }
                        }).collect_view()}
                    </ul>
                    <button disabled=move || busy.get() || picked.with(|p| p.is_empty()) on:click=add>
                        {move || match picked.with(|p| p.len()) {
                            1 => "Add 1 card".to_string(),
                            n => format!("Add {n} cards"),
                        }}
                    </button>
                }.into_any()
            })}
        </aside>
    }
}
