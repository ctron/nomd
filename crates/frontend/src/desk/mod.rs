//! The desk page.

mod canvas;
mod geom;
mod import;
mod inspector;
mod refs;
mod session;

pub use session::{resume_hint, state_class};
mod state;
pub(crate) mod work;

use crate::{
    api,
    live::{self, LiveStatus},
};
use canvas::{Canvas, Viewport};
use inspector::Inspector;
use leptos::{prelude::*, task::spawn_local};
use leptos_router::hooks::{use_location, use_navigate, use_params_map};
use nomd_common::api::{EdgeKind, NewNode, NodeKind, NodeStatus, ServerEvent, UpdateDesk};
use send_wrapper::SendWrapper;
use state::{DeskState, Selection};

#[component]
pub fn DeskPage() -> impl IntoView {
    let params = use_params_map();
    // the page is re-created when the route parameter changes
    move || {
        params
            .with(|p| p.get("id").and_then(|id| id.parse::<i64>().ok()))
            .map(|id| view! { <DeskView desk_id=id /> })
    }
}

#[component]
fn DeskView(desk_id: i64) -> impl IntoView {
    let state = DeskState::new(desk_id);
    let viewport_key = format!("nomd.desk.{desk_id}.viewport");
    let storage = window().local_storage().ok().flatten();
    let saved = storage
        .as_ref()
        .and_then(|storage| storage.get_item(&viewport_key).ok().flatten())
        .and_then(|json| Viewport::from_saved(&json));
    let viewport = RwSignal::new(saved.unwrap_or_default());
    if let Some(storage) = storage {
        Effect::watch(
            move || viewport.get(),
            move |current, _, _| {
                if let Ok(json) = serde_json::to_string(current) {
                    let _ = storage.set_item(&viewport_key, &json);
                }
            },
            false,
        );
    }
    let connect_kind = RwSignal::new(EdgeKind::DependsOn);
    let status = RwSignal::new(LiveStatus::Connecting);
    let show_inbox = RwSignal::new(false);
    let show_import = RwSignal::new(false);
    let show_work = RwSignal::new(false);
    // the session inbox closes on a click outside it (or its toggle), and on Escape
    let outside = window_event_listener(leptos::ev::pointerdown, move |ev| {
        use wasm_bindgen::JsCast;
        if !show_inbox.get_untracked() {
            return;
        }
        let inside = ev
            .target()
            .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
            .is_some_and(|el| el.closest(".inbox, [data-inbox-toggle]").ok().flatten().is_some());
        if !inside {
            show_inbox.set(false);
        }
    });
    let escape = window_event_listener(leptos::ev::keydown, move |ev| {
        if ev.key() == "Escape" && show_inbox.get_untracked() {
            show_inbox.set(false);
        }
        if ev.key() == "Escape" {
            show_work.set(false);
        }
        if ev.key() == "Escape" && show_import.get_untracked() {
            show_import.set(false);
        }
    });
    on_cleanup(move || {
        outside.remove();
        escape.remove();
    });
    let not_found = RwSignal::new(false);
    let auth = expect_context::<crate::Auth>();

    // only the response of the latest snapshot request is applied
    let load_seq = StoredValue::new(0u64);
    let load = move || {
        let seq = load_seq.get_value() + 1;
        load_seq.set_value(seq);
        spawn_local(async move {
            let res = api::snapshot(desk_id).await;
            let sessions = api::sessions().await;
            let desks = api::desks().await;
            if load_seq.get_value() != seq {
                return;
            }
            if let Ok(list) = sessions {
                state.set_sessions(list);
            }
            if let Ok(list) = desks {
                state.desks.set(list.into_iter().map(|d| (d.id, d)).collect());
            }
            match res {
                Ok(s) => state.apply_snapshot(s),
                Err(api::ApiError::Status(404, _)) => not_found.set(true),
                Err(api::ApiError::Unauthorized) => auth.me.set(None),
                Err(e) => state.show_error(e.to_string()),
            }
        });
    };

    load();
    let live = live::connect(status, move |ev| match ev {
        // (re)connected or missed events: reload everything
        ServerEvent::Hello | ServerEvent::Resync => load(),
        ServerEvent::Change(c) => state.apply(*c),
    });
    let live = SendWrapper::new(live);
    on_cleanup(move || live.close());

    Effect::new(move |_| {
        if status.get() == LiveStatus::Unauthorized {
            auth.me.set(None);
        }
    });

    let navigate = use_navigate();
    Effect::new(move |_| {
        if state.deleted.get() {
            navigate("/", Default::default());
        }
    });

    // errors and notices disappear after a while
    Effect::new(move |_| {
        if state.error.get().is_some() {
            set_timeout(move || state.error.set(None), std::time::Duration::from_secs(6));
        }
    });
    Effect::new(move |_| {
        if state.notice.get().is_some() {
            set_timeout(move || state.notice.set(None), std::time::Duration::from_secs(4));
        }
    });

    // `#<card id>`: the card selected in the sidebar is in the URL, and a URL
    // with one (a card link, back/forward) selects that card once it is loaded
    let hash = use_location().hash;
    let wanted = Memo::new(move |_| hash.with(|h| h.trim_start_matches('#').parse::<i64>().ok()));
    // the last card id taken over from (or written into) the URL
    let synced = StoredValue::new(None::<i64>);
    let pending = StoredValue::new(wanted.get_untracked().is_some());
    Effect::new(move |_| {
        let Some(id) = wanted.get() else {
            synced.set_value(None);
            return;
        };
        if synced.get_value() == Some(id) || !state.nodes.with(|m| m.contains_key(&id)) {
            return;
        }
        synced.set_value(Some(id));
        pending.set_value(false);
        state.selection.set(Selection::Node(id));
    });
    let navigate_select = use_navigate();
    Effect::new(move |_| {
        let selected = match state.selection.get() {
            Selection::Node(id) => Some(id),
            _ => None,
        };
        // keep a card link until its card is there to be selected (or another one is)
        if (pending.get_value() && selected.is_none()) || selected == synced.get_value() {
            return;
        }
        pending.set_value(false);
        synced.set_value(selected);
        let url = match selected {
            Some(id) => format!("/desk/{desk_id}#{id}"),
            None => format!("/desk/{desk_id}"),
        };
        navigate_select(&url, leptos_router::NavigateOptions { replace: true, scroll: false, ..Default::default() });
    });

    Effect::new(move |_| {
        let selection = state.selection.get();
        let cards = selection.cards();
        let visible: Vec<_> = cards
            .iter()
            .copied()
            .filter(|&id| !state.nodes.with(|m| m.contains_key(&id)) || state.visible(id))
            .collect();
        if visible.len() != cards.len() {
            state.selection.set(Selection::from_cards(visible));
        }
    });

    // view filters: done cards and cards put away
    let count = move |f: fn(&nomd_common::api::Node) -> bool| state.nodes.with(|m| m.values().filter(|n| n.with(f)).count());
    let work_count = move || count(work::includes);
    let done_count = move || count(|n| n.status == NodeStatus::Done && n.kind != NodeKind::Portal);
    let hidden_count = move || count(|n| n.hidden);
    let show_done = move || state.desk.with(|d| d.as_ref().is_some_and(|d| !d.hide_done));
    let show_hidden = move || state.desk.with(|d| d.as_ref().is_some_and(|d| d.show_hidden));
    let pinned = move || state.desk.with(|d| d.as_ref().is_some_and(|d| d.pinned));
    let set_view = move |upd: UpdateDesk| {
        spawn_local(async move {
            match api::update_desk(desk_id, upd).await {
                Ok(d) => state.set_desk(d),
                Err(e) => state.show_error(e.to_string()),
            }
        });
    };

    // a portal to another desk (or a new one), near the top left of the view
    let add_portal = move |ev: leptos::ev::Event| {
        let choice = event_target_value(&ev);
        // back to the "+ Desk link" label
        if let Some(sel) = ev.target().and_then(|t| wasm_bindgen::JsCast::dyn_into::<web_sys::HtmlSelectElement>(t).ok()) {
            sel.set_value("");
        }
        let v = viewport.get_untracked();
        let index = state.nodes.with_untracked(|m| m.len()) as f64 % 4.0;
        let (x, y) = (((320.0 - v.px) / v.zoom + index * 30.0).round(), ((140.0 - v.py) / v.zoom + index * 30.0).round());
        spawn_local(async move {
            let target = match choice.as_str() {
                "" => return,
                "new" => {
                    let Ok(Some(name)) = window().prompt_with_message("Name of the new desk") else { return };
                    if name.trim().is_empty() {
                        return;
                    }
                    match api::create_desk(name).await {
                        Ok(d) => d.id,
                        Err(e) => return state.show_error(e.to_string()),
                    }
                }
                id => match id.parse::<i64>() {
                    Ok(id) => id,
                    Err(_) => return,
                },
            };
            let new = NewNode { kind: NodeKind::Portal, target_desk_id: Some(target), x, y, ..Default::default() };
            match api::create_node(desk_id, new).await {
                Ok(n) => {
                    let id = n.id;
                    state.upsert_node(n);
                    state.selection.set(Selection::Node(id));
                    state.refresh_desks();
                }
                Err(e) => state.show_error(e.to_string()),
            }
        });
    };
    // desks this one has no link to yet (a desk needs only one link to another)
    let other_desks = move || {
        let linked = state.nodes.with(|m| {
            m.values().filter_map(|n| n.with(|n| n.target_desk_id)).collect::<std::collections::HashSet<_>>()
        });
        state.desks.with(|m| {
            m.values()
                .filter(|d| d.id != desk_id && !linked.contains(&d.id))
                .map(|d| (d.id, d.name.clone()))
                .collect::<Vec<_>>()
        })
    };

    let rename = move |_| {
        let Some(desk) = state.desk.get_untracked() else { return };
        let Ok(Some(name)) = window().prompt_with_message_and_default("Rename desk", &desk.name) else {
            return;
        };
        if name.trim().is_empty() || name == desk.name {
            return;
        }
        spawn_local(async move {
            let upd = UpdateDesk { name: Some(name), version: Some(desk.version), ..Default::default() };
            match api::update_desk(desk.id, upd).await {
                Ok(d) => state.set_desk(d),
                Err(e) => state.show_error(e.to_string()),
            }
        });
    };

    let add_node = move |_| {
        // in the middle of the visible area
        let v = viewport.get_untracked();
        let w = window();
        let width = w.inner_width().ok().and_then(|v| v.as_f64()).unwrap_or(800.0);
        let height = w.inner_height().ok().and_then(|v| v.as_f64()).unwrap_or(600.0);
        canvas::create_node_at(state, (width / 2.0 - v.px) / v.zoom, (height / 2.0 - 60.0 - v.py) / v.zoom);
    };

    view! {
        <Show
            when=move || !not_found.get()
            fallback=|| view! { <div class="empty">"This desk does not exist." <a href="/">"Back"</a></div> }
        >
            <div class="desk">
                <Canvas state viewport connect_kind />
                // laid out only once the desk is loaded: its name would push everything aside
                <div class="toolbar" class:loading=move || state.desk.with(Option::is_none)>
                    <a href="/" class="back" title="All desks">"←"</a>
                    <strong class="desk-name" title="Click to rename" on:click=rename>
                        {move || state.desk.get().map(|d| d.name)}
                    </strong>
                    <button
                        class="star"
                        class:active=pinned
                        title=move || if pinned() { "Unpin: remove from the navigation bar" } else { "Pin: show in the navigation bar and on top of the desk list" }
                        aria-label=move || if pinned() { "Unpin desk" } else { "Pin desk" }
                        aria-pressed=move || if pinned() { "true" } else { "false" }
                        on:click=move |_| set_view(UpdateDesk { pinned: Some(!pinned()), ..Default::default() })
                    >
                        {move || if pinned() { "★" } else { "☆" }}
                    </button>
                    <span class="seg" role="group" aria-label="Add to desk">
                        <button on:click=add_node>"+ Node"</button>
                        <select class="add-portal" title="A card that leads to another desk; drop cards on it to move them there" on:change=add_portal>
                            <option value="" selected>"+ Desk link"</option>
                            {move || other_desks().into_iter().map(|(id, name)| view! { <option value=id.to_string()>{name}</option> }).collect_view()}
                            <option value="new">"New desk…"</option>
                        </select>
                    </span>
                    <button
                        class="link"
                        class:active=move || show_import.get()
                        title="Make cards from GitHub or JIRA issues"
                        on:click=move |_| {
                            show_work.set(false);
                            show_inbox.set(false);
                            show_import.update(|v| *v = !*v);
                        }
                    >
                        "Import"
                    </button>
                    <span class="seg" title="Kind of new connections">
                        <button
                            class:active=move || connect_kind.get() == EdgeKind::DependsOn
                            on:click=move |_| connect_kind.set(EdgeKind::DependsOn)
                        >
                            "depends on"
                        </button>
                        <button
                            class:active=move || connect_kind.get() == EdgeKind::RelatesTo
                            on:click=move |_| connect_kind.set(EdgeKind::RelatesTo)
                        >
                            "relates to"
                        </button>
                    </span>
                    <span class="seg" role="group" aria-label="Desk panels">
                        <button
                            data-inbox-toggle
                            class:active=move || show_inbox.get()
                            title="Sessions not on this desk"
                            on:click=move |_| {
                                show_work.set(false);
                                show_import.set(false);
                                show_inbox.update(|v| *v = !*v);
                            }
                        >
                            {move || format!("Sessions ({})", session::inbox(state).len())}
                        </button>
                        <button
                            class:active=move || show_work.get()
                            aria-expanded=move || show_work.get().to_string()
                            on:click=move |_| {
                                show_inbox.set(false);
                                show_import.set(false);
                                show_work.update(|v| *v = !*v);
                            }
                        >
                            {move || format!("Work ({})", work_count())}
                        </button>
                    </span>
                    <span class="seg filter" title="Which cards to show on this desk">
                        <button
                            class:active=show_done
                            title="Cards that are done"
                            on:click=move |_| set_view(UpdateDesk { hide_done: Some(show_done()), ..Default::default() })
                        >
                            "done " <span class="count">{done_count}</span>
                        </button>
                        <button
                            class:active=show_hidden
                            title="Cards you have hidden"
                            on:click=move |_| set_view(UpdateDesk { show_hidden: Some(!show_hidden()), ..Default::default() })
                        >
                            "hidden " <span class="count">{hidden_count}</span>
                        </button>
                    </span>
                    <button class="link" title="Reset view" on:click=move |_| viewport.set(Viewport::default())>
                        {move || format!("{:.0}%", viewport.get().zoom * 100.0)}
                    </button>
                    <span
                        class=move || format!("live {:?}", status.get()).to_lowercase()
                        title=move || format!("{:?}", status.get())
                    ></span>
                </div>
                <Inspector state />
                <Show when=move || show_work.get()>
                    <work::WorkPanel state />
                </Show>
                <Show when=move || state.selection.get() == Selection::Sessions>
                    <session::SessionBrowser state viewport />
                </Show>
                <Show when=move || show_inbox.get()>
                    <session::Inbox state viewport open=show_inbox />
                </Show>
                <Show when=move || show_import.get()>
                    <import::ImportPanel state viewport open=show_import />
                </Show>
                {move || state.error.get().map(|e| view! {
                    <div class="toast" on:click=move |_| state.error.set(None)>{e}</div>
                })}
                {move || state.notice.get().map(|m| view! {
                    <div class="toast notice" on:click=move |_| state.notice.set(None)>{m}</div>
                })}
                {move || (state.nodes.with(|m| m.is_empty()) && state.desk.with(|d| d.is_some())).then(|| view! {
                    <div class="hint">"Double-click anywhere to add a node. Drag a node's right dot onto another node to connect them."</div>
                })}
            </div>
        </Show>
    }
}
