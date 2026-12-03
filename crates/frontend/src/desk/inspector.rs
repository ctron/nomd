//! Side panel for the selected node or edge.

use super::state::{DeskState, Selection};
use crate::api;
use leptos::{prelude::*, task::spawn_local};
use nomd_common::api::{EdgeKind, Node, NodeKind, NodeStatus, UpdateNode};

#[component]
pub fn Inspector(state: DeskState) -> impl IntoView {
    // only re-create the editor when the selection changes, not on every node update
    move || match state.selection.get() {
        Selection::None | Selection::Sessions => None,
        Selection::Node(id) => state.node(id).map(|node| {
            let node = RwSignal::from(node);
            match node.with_untracked(|n| n.target_desk_id) {
                Some(desk) => view! { <PortalPanel state node desk /> }.into_any(),
                None => view! { <NodeEditor state node /> }.into_any(),
            }
        }),
        Selection::Edge(id) => Some(view! { <EdgePanel state id /> }.into_any()),
    }
}

#[component]
fn NodeEditor(state: DeskState, node: RwSignal<Node>) -> impl IntoView {
    let initial = node.get_untracked();
    let id = initial.id;
    let base = RwSignal::new(initial.version);
    let title = RwSignal::new(initial.title.clone());
    let body = RwSignal::new(initial.body.clone());
    let status = RwSignal::new(initial.status);
    let kind = RwSignal::new(initial.kind);
    let color = RwSignal::new(initial.color.clone().unwrap_or_default());
    let dirty = RwSignal::new(false);
    // a node just created on the canvas: select its title, ready to be typed over
    let title_ref = NodeRef::<leptos::html::Input>::new();
    Effect::new(move |_| {
        if let Some(input) = title_ref.get()
            && state.fresh.get_untracked() == Some(id)
        {
            state.fresh.set(None);
            // after the value is in (it is set reactively, which clears a selection)
            request_animation_frame(move || {
                let _ = input.focus();
                input.select();
            });
        }
    });
    let saving = RwSignal::new(false);

    let reset = move |n: &Node| {
        base.set(n.version);
        title.set(n.title.clone());
        body.set(n.body.clone());
        status.set(n.status);
        kind.set(n.kind);
        color.set(n.color.clone().unwrap_or_default());
        dirty.set(false);
    };

    // follow remote changes as long as nothing was edited here
    Effect::new(move |_| {
        let n = node.get();
        if n.version != base.get_untracked() && !dirty.get_untracked() {
            reset(&n);
        }
    });
    let stale = move || dirty.get() && node.with(|n| n.version) != base.get();

    let save = move || {
        let upd = UpdateNode {
            version: Some(base.get_untracked()),
            title: Some(title.get_untracked()),
            body: Some(body.get_untracked()),
            ..Default::default()
        };
        saving.set(true);
        spawn_local(async move {
            match api::update_node(id, upd).await {
                Ok(n) => {
                    reset(&n);
                    state.upsert_node(n);
                }
                Err(e) if e.is_conflict() => {
                    state.show_error("This node was changed elsewhere. Your edits are kept: review and save again.");
                    if let Ok(n) = api::get_node(id).await {
                        base.set(n.version);
                        state.upsert_node(n);
                    }
                }
                Err(e) => state.show_error(e.to_string()),
            }
            saving.set(false);
        });
    };

    // status, kind and color apply right away; title and notes wait for Save
    let apply = move |upd: UpdateNode| {
        spawn_local(async move {
            match api::update_node(id, upd).await {
                Ok(n) => {
                    if dirty.get_untracked() {
                        // keep the unsaved title/notes, now based on this version
                        base.set(n.version);
                    } else {
                        reset(&n);
                    }
                    state.upsert_node(n);
                }
                Err(e) => {
                    state.show_error(e.to_string());
                    reset(&node.get_untracked());
                }
            }
        });
    };

    let delete = move |_| {
        let title = node.with_untracked(|n| n.title.clone());
        if !window()
            .confirm_with_message(&format!("Delete \"{title}\"?"))
            .unwrap_or(false)
        {
            return;
        }
        spawn_local(async move {
            match api::delete_node(id).await {
                Ok(()) => state.remove_node(id),
                Err(e) => state.show_error(e.to_string()),
            }
        });
    };

    let edited = move || dirty.set(true);

    view! {
        <aside class="inspector">
            {initial.session_id.map(|sid| view! { <super::session::SessionDetails state session_id=sid /> })}
            <form on:submit=move |ev| {
                ev.prevent_default();
                save();
            }>
                <label>
                    "Title"
                    <input
                        type="text"
                        class="title"
                        node_ref=title_ref
                        prop:value=title
                        on:input=move |ev| {
                            title.set(event_target_value(&ev));
                            edited();
                        }
                    />
                </label>
                <div class="row">
                    <label>
                        "Status"
                        <select
                            prop:value=move || status.get().as_str()
                            on:change=move |ev| {
                                if let Ok(s) = event_target_value(&ev).parse() {
                                    status.set(s);
                                    apply(UpdateNode { status: Some(s), ..Default::default() });
                                }
                            }
                        >
                            {NodeStatus::ALL
                                .iter()
                                .map(|s| view! { <option value=s.as_str()>{s.as_str()}</option> })
                                .collect_view()}
                        </select>
                    </label>
                    <label class:hidden=move || kind.get() == NodeKind::Session>
                        "Kind"
                        <select
                            prop:value=move || kind.get().as_str()
                            on:change=move |ev| {
                                if let Ok(k) = event_target_value(&ev).parse() {
                                    kind.set(k);
                                    apply(UpdateNode { kind: Some(k), ..Default::default() });
                                }
                            }
                        >
                            {[NodeKind::Task, NodeKind::Note]
                                .iter()
                                .map(|k| view! { <option value=k.as_str()>{k.as_str()}</option> })
                                .collect_view()}
                        </select>
                    </label>
                    <label>
                        "Color"
                        <span class="color">
                            <input
                                type="color"
                                prop:value=move || {
                                    let c = color.get();
                                    if c.len() == 7 { c } else { "#3b6fd8".into() }
                                }
                                on:input=move |ev| color.set(event_target_value(&ev))
                                on:change=move |ev| {
                                    let c = event_target_value(&ev);
                                    color.set(c.clone());
                                    apply(UpdateNode { color: Some(Some(c)), ..Default::default() });
                                }
                            />
                            <button
                                type="button"
                                class="link small"
                                title="No color"
                                on:click=move |_| {
                                    color.set(String::new());
                                    apply(UpdateNode { color: Some(None), ..Default::default() });
                                }
                            >
                                "×"
                            </button>
                        </span>
                    </label>
                </div>
                <label class="grow">
                    "Notes"
                    <textarea
                        prop:value=body
                        on:input=move |ev| {
                            body.set(event_target_value(&ev));
                            edited();
                        }
                        on:keydown=move |ev| {
                            if ev.key() == "Enter" && (ev.ctrl_key() || ev.meta_key()) {
                                ev.prevent_default();
                                save();
                            }
                        }
                    ></textarea>
                </label>
                <super::refs::RefEditor state node_id=id />
                {move || stale().then(|| view! { <div class="warn">"Changed elsewhere since you started editing."</div> })}
                <div class="row">
                    <button type="submit" disabled=move || !dirty.get() || saving.get()>"Save"</button>
                    <button
                        type="button"
                        class="link"
                        disabled=move || !dirty.get()
                        on:click=move |_| reset(&node.get_untracked())
                    >
                        "Revert"
                    </button>
                    <span class="spacer"></span>
                    <HideButton
                        state
                        node
                        saved=Callback::new(move |n: Node| {
                            if dirty.try_get_untracked().unwrap_or(false) {
                                // keep the unsaved title/notes, now based on this version
                                base.set(n.version);
                            } else {
                                reset(&n);
                            }
                        })
                    />
                    <button type="button" class="danger" on:click=delete>"Delete"</button>
                </div>
            </form>
        </aside>
    }
}

#[component]
fn EdgePanel(state: DeskState, id: i64) -> impl IntoView {
    let edge = move || state.edges.with(|m| m.get(&id).cloned());
    let title = move |nid: i64| {
        state
            .nodes
            .with(|m| m.get(&nid).map(|n| n.with(|n| n.title.clone())))
            .unwrap_or_else(|| "?".into())
    };
    let delete = move |_| super::canvas::delete_edge(state, id);

    move || {
        edge().map(|e| {
            let verb = match e.kind {
                EdgeKind::DependsOn => "depends on",
                EdgeKind::RelatesTo => "relates to",
            };
            view! {
                <aside class="inspector">
                    <p>
                        <strong>{title(e.from)}</strong>
                        " "
                        <span class="muted">{verb}</span>
                        " "
                        <strong>{title(e.to)}</strong>
                    </p>
                    <div class="row">
                        <span class="spacer"></span>
                        <button type="button" class="danger" title="Del" on:click=delete>"Remove connection"</button>
                    </div>
                </aside>
            }
        })
    }
}

/// A desk link (portal) is selected.
#[component]
fn PortalPanel(state: DeskState, node: RwSignal<Node>, desk: i64) -> impl IntoView {
    let id = node.with_untracked(|n| n.id);
    let name = move || {
        state
            .desks
            .with(|m| m.get(&desk).map(|d| d.name.clone()))
            .unwrap_or_else(|| node.with(|n| n.title.clone()))
    };
    let cards = move || state.desks.with(|m| m.get(&desk).and_then(|d| d.cards)).unwrap_or(0);
    let remove = move |_| {
        spawn_local(async move {
            match api::delete_node(id).await {
                Ok(()) => state.remove_node(id),
                Err(e) => state.show_error(e.to_string()),
            }
        });
    };
    view! {
        <aside class="inspector">
            <div class="portal-panel">
                <span class="field-label">"Desk link"</span>
                <h3>"⇢ " {name}</h3>
                <p class="muted small">
                    {move || format!("{} cards. ", cards())}
                    "Drop a card on this link to move it to that desk; its connections follow the choice in Settings."
                </p>
                <div class="row">
                    <a class="button" href=format!("/desk/{desk}")>"Open desk"</a>
                    <span class="spacer"></span>
                    <HideButton state node />
                    <button type="button" class="danger" title="Removes only the link, not the desk" on:click=remove>
                        "Remove"
                    </button>
                </div>
            </div>
        </aside>
    }
}

/// Put a card away (or back), whatever its status.
#[component]
fn HideButton(
    state: DeskState,
    node: RwSignal<Node>,
    /// told about the saved node (the editor keeps its unsaved edits)
    #[prop(optional)]
    saved: Option<Callback<Node>>,
) -> impl IntoView {
    let hidden = move || node.with(|n| n.hidden);
    let toggle = move |_| {
        let (id, upd) = node.with_untracked(|n| (n.id, UpdateNode { hidden: Some(!n.hidden), ..Default::default() }));
        spawn_local(async move {
            match api::update_node(id, upd).await {
                Ok(n) => {
                    // the editor is gone if hiding deselected the card
                    if let Some(cb) = saved {
                        cb.try_run(n.clone());
                    }
                    state.upsert_node(n);
                }
                Err(e) => state.show_error(e.to_string()),
            }
        });
    };
    view! {
        <button
            type="button"
            class="link"
            title=move || if hidden() { "Show this card again" } else { "Hide this card (shown only with the \"hidden\" filter)" }
            on:click=toggle
        >
            {move || if hidden() { "Unhide" } else { "Hide" }}
        </button>
    }
}
