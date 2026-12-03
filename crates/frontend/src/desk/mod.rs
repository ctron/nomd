//! The desk page.

mod canvas;
mod geom;
mod inspector;
mod refs;
mod session;

pub use session::{resume_hint, state_class};
mod state;

use crate::{
    api,
    live::{self, LiveStatus},
};
use canvas::{Canvas, Viewport};
use inspector::Inspector;
use leptos::{prelude::*, task::spawn_local};
use leptos_router::hooks::{use_navigate, use_params_map};
use nomd_common::api::{EdgeKind, ServerEvent};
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
    let viewport = RwSignal::new(Viewport::default());
    let connect_kind = RwSignal::new(EdgeKind::DependsOn);
    let status = RwSignal::new(LiveStatus::Connecting);
    let show_inbox = RwSignal::new(false);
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
            if load_seq.get_value() != seq {
                return;
            }
            if let Ok(list) = sessions {
                state.set_sessions(list);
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
    on_cleanup(move || {
        if let Some(l) = live.take() {
            l.close();
        }
    });

    // the event stream gives up e.g. when the session expired
    Effect::new(move |_| {
        if status.get() == LiveStatus::Closed {
            spawn_local(async move {
                if api::me().await.is_err() {
                    auth.me.set(None);
                }
            });
        }
    });

    let navigate = use_navigate();
    Effect::new(move |_| {
        if state.deleted.get() {
            navigate("/", Default::default());
        }
    });

    // errors disappear after a while
    Effect::new(move |_| {
        if state.error.get().is_some() {
            set_timeout(move || state.error.set(None), std::time::Duration::from_secs(6));
        }
    });

    let rename = move |_| {
        let Some(desk) = state.desk.get_untracked() else { return };
        let Ok(Some(name)) = window().prompt_with_message_and_default("Rename desk", &desk.name) else {
            return;
        };
        if name.trim().is_empty() || name == desk.name {
            return;
        }
        spawn_local(async move {
            let upd = nomd_common::api::UpdateDesk { name, version: desk.version };
            match api::update_desk(desk.id, upd).await {
                Ok(d) => state.desk.set(Some(d)),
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
                <div class="toolbar">
                    <a href="/" class="back" title="All desks">"←"</a>
                    <strong class="desk-name" title="Click to rename" on:click=rename>
                        {move || state.desk.get().map(|d| d.name)}
                    </strong>
                    <button on:click=add_node>"+ Node"</button>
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
                    <button
                        class="link"
                        data-inbox-toggle
                        class:active=move || show_inbox.get()
                        title="Sessions not on this desk"
                        on:click=move |_| show_inbox.update(|v| *v = !*v)
                    >
                        {move || format!("Sessions ({})", session::inbox(state).len())}
                    </button>
                    <button class="link" title="Reset view" on:click=move |_| viewport.set(Viewport::default())>
                        {move || format!("{:.0}%", viewport.get().zoom * 100.0)}
                    </button>
                    <span
                        class=move || format!("live {:?}", status.get()).to_lowercase()
                        title=move || format!("{:?}", status.get())
                    ></span>
                </div>
                <Inspector state />
                <Show when=move || state.selection.get() == Selection::Sessions>
                    <session::SessionBrowser state viewport />
                </Show>
                <Show when=move || show_inbox.get()>
                    <session::Inbox state viewport open=show_inbox />
                </Show>
                {move || state.error.get().map(|e| view! {
                    <div class="toast" on:click=move |_| state.error.set(None)>{e}</div>
                })}
                {move || (state.nodes.with(|m| m.is_empty()) && state.desk.with(|d| d.is_some())).then(|| view! {
                    <div class="hint">"Double-click anywhere to add a node. Drag a node's right dot onto another node to connect them."</div>
                })}
            </div>
        </Show>
    }
}
