//! Side panel for the selected node or edge.

use super::state::{DeskState, Selection};
use crate::api;
use leptos::{prelude::*, task::spawn_local};
use nomd_common::api::{StartAgent, EdgeKind, Node, NodeKind, NodeStatus, UpdateNode};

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

/// The card's id (`#42`, as the CLI and agents name it); a click copies a link to the card.
#[component]
fn CardId(state: DeskState, id: i64) -> impl IntoView {
    let copy = move |_| {
        let link = format!("{}/node/{id}", crate::util::origin());
        let promise = window().navigator().clipboard().write_text(&link);
        spawn_local(async move {
            match wasm_bindgen_futures::JsFuture::from(promise).await {
                Ok(_) => state.show_notice(format!("Copied the link to card #{id}")),
                Err(_) => state.show_error(format!("Could not copy the link to card #{id}")),
            }
        });
    };
    view! {
        <button type="button" class="link card-id" title="Card id: click to copy a link to this card" on:click=copy>
            {format!("#{id}")}
        </button>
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
    // the title is plain text until edited; a node just created on the canvas
    // (or one without a title) starts with its title selected, ready to be typed over
    let fresh = state.fresh.get_untracked() == Some(id);
    let editing_title = RwSignal::new(fresh || initial.title.is_empty());
    let title_ref = NodeRef::<leptos::html::Input>::new();
    Effect::new(move |_| {
        if let Some(input) = title_ref.get() {
            if state.fresh.get_untracked() == Some(id) {
                state.fresh.set(None);
            }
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
                    editing_title.set(n.title.is_empty());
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

    let delete = move |_| super::canvas::confirm_delete_node(state, id);

    let edited = move || dirty.set(true);
    // a card just created opens on its card tab, not on the one chosen last
    let tab = RwSignal::new(if fresh { Tab::Card } else { remembered_tab() });

    view! {
        <aside class="inspector">
            <form on:submit=move |ev| {
                ev.prevent_default();
                save();
            }>
                {move || if editing_title.get() {
                    view! {
                        <input
                            type="text"
                            class="title"
                            aria-label="Title"
                            placeholder="Title"
                            node_ref=title_ref
                            prop:value=title
                            on:input=move |ev| {
                                title.set(event_target_value(&ev));
                                edited();
                            }
                            on:keydown=move |ev| {
                                if ev.key() == "Escape" {
                                    ev.prevent_default();
                                    let (t, b) = node.with_untracked(|n| (n.title.clone(), n.body.clone()));
                                    title.set(t);
                                    // nothing else edited: nothing left to save
                                    if body.get_untracked() == b {
                                        dirty.set(false);
                                    }
                                    editing_title.set(false);
                                }
                            }
                            // an edited title stays until saved, like the notes
                            on:blur=move |_| {
                                if !title.get_untracked().is_empty() {
                                    editing_title.set(false);
                                }
                            }
                        />
                    }
                        .into_any()
                } else {
                    view! {
                        <div class="row title-row">
                            <h2 class="title-text" on:dblclick=move |_| editing_title.set(true)>{move || title.get()}</h2>
                            <span class="title-actions">
                                <button
                                    type="button"
                                    class="link edit-title"
                                    title="Edit the title"
                                    aria-label="Edit the title"
                                    on:click=move |_| editing_title.set(true)
                                >
                                    "✎"
                                </button>
                                <CardId state id />
                            </span>
                        </div>
                    }
                        .into_any()
                }}
                <Show when=move || { status.track(); super::refs::done_hint(state, id) }>
                    <div class="done-hint">
                        <span>"Everything this card references is closed."</span>
                        <button type="button" class="small" on:click=move |_| {
                            status.set(NodeStatus::Done);
                            apply(UpdateNode { status: Some(NodeStatus::Done), ..Default::default() });
                        }>"Mark done"</button>
                    </div>
                </Show>
                <Tabs state node tab />
                <div class="tab-panel" id="tab-card" role="tabpanel" aria-labelledby="tab-card-btn" class:hidden=move || tab.get() != Tab::Card>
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
                                {NodeKind::PLAIN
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
                                    // the swatch shows --node-color, like the card: without a
                                    // color that is the default of the theme and kind of card
                                    class:session=move || node.with(|n| n.session_id.is_some())
                                    style=move || {
                                        let c = color.get();
                                        if c.is_empty() { c } else { format!("--node-color: {c};") }
                                    }
                                    prop:value=move || {
                                        let c = color.get();
                                        if c.len() == 7 { c } else { "#dcdad5".into() }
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
                                    class:hidden=move || color.with(|c| c.is_empty())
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
                    <MoveBox state node />
                </div>
                <div class="tab-panel" id="tab-links" role="tabpanel" aria-labelledby="tab-links-btn" class:hidden=move || tab.get() != Tab::Links>
                    <super::refs::RefEditor state node_id=id />
                    <RemoteLinks state node />
                </div>
                <div class="tab-panel" id="tab-agent" role="tabpanel" aria-labelledby="tab-agent-btn" class:hidden=move || tab.get() != Tab::Agent>
                    // follows the card: it becomes a session card when its session reports
                    {move || match node.with(|n| n.session_id) {
                        Some(sid) => view! { <super::session::SessionDetails state session_id=sid card_id=id /> }.into_any(),
                        None => view! { <StartBox state node /> }.into_any(),
                    }}
                </div>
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

/// The sections of the card editor, along a card's life: what it is (and on
/// which desk), what it links to, and the agent working on it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Card,
    Links,
    Agent,
}

impl Tab {
    const ALL: [Tab; 3] = [Tab::Card, Tab::Links, Tab::Agent];

    fn as_str(self) -> &'static str {
        match self {
            Tab::Card => "card",
            Tab::Links => "links",
            Tab::Agent => "agent",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Tab::Card => "Card",
            Tab::Links => "Links",
            Tab::Agent => "Agent",
        }
    }
}

const TAB_KEY: &str = "nomd.inspector_tab";

/// The tab chosen last, so the next card opens on it too.
fn remembered_tab() -> Tab {
    let stored = window().local_storage().ok().flatten().and_then(|ls| ls.get_item(TAB_KEY).ok().flatten());
    Tab::ALL.into_iter().find(|t| Some(t.as_str()) == stored.as_deref()).unwrap_or(Tab::Card)
}

fn remember_tab(t: Tab) {
    if let Ok(Some(ls)) = window().local_storage() {
        let _ = ls.set_item(TAB_KEY, t.as_str());
    }
}

/// The tab bar of the card editor, with a hint of what is behind each tab.
#[component]
fn Tabs(state: DeskState, node: RwSignal<Node>, tab: RwSignal<Tab>) -> impl IntoView {
    let id = node.with_untracked(|n| n.id);
    let select = move |t: Tab| {
        tab.set(t);
        remember_tab(t);
    };
    let badge = move |t: Tab| -> Option<AnyView> {
        match t {
            Tab::Card => None,
            Tab::Links => {
                let n = state.refs.with(|m| m.values().filter(|r| r.node_id == id).count());
                (n > 0).then(|| view! { <span class="tab-count">{n}</span> }.into_any())
            }
            Tab::Agent => {
                let st = node.with(|n| n.session_id).and_then(|sid| state.sessions.with(|m| m.get(&sid).map(|s| s.state)))?;
                Some(view! { <span class=format!("tab-dot session-{}", st.as_str()) title=st.label()></span> }.into_any())
            }
        }
    };
    // arrow keys move between the tabs
    let keydown = move |ev: leptos::ev::KeyboardEvent| {
        let i = Tab::ALL.iter().position(|t| *t == tab.get_untracked()).unwrap_or(0);
        let next = match ev.key().as_str() {
            "ArrowRight" => (i + 1) % Tab::ALL.len(),
            "ArrowLeft" => (i + Tab::ALL.len() - 1) % Tab::ALL.len(),
            "Home" => 0,
            "End" => Tab::ALL.len() - 1,
            _ => return,
        };
        ev.prevent_default();
        select(Tab::ALL[next]);
        if let Some(el) = document().get_element_by_id(&format!("tab-{}-btn", Tab::ALL[next].as_str()))
            && let Ok(el) = wasm_bindgen::JsCast::dyn_into::<web_sys::HtmlElement>(el)
        {
            let _ = el.focus();
        }
    };
    view! {
        <div class="tabs" role="tablist" aria-label="Card sections" on:keydown=keydown>
            {Tab::ALL
                .into_iter()
                .map(|t| {
                    let on = move || tab.get() == t;
                    view! {
                        <button
                            type="button"
                            role="tab"
                            id=format!("tab-{}-btn", t.as_str())
                            aria-controls=format!("tab-{}", t.as_str())
                            aria-selected=move || on().to_string()
                            tabindex=move || if on() { "0" } else { "-1" }
                            class:active=on
                            on:click=move |_| select(t)
                        >
                            {t.label()}
                            {move || badge(t)}
                        </button>
                    }
                })
                .collect_view()}
        </div>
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
    let remove = move |_| super::canvas::confirm_delete_node(state, id);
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

const AGENT_KEY: &str = "nomd.start_agent";

/// The agent chosen last time (no default: the user picks one).
fn remembered_agent() -> Option<StartAgent> {
    window().local_storage().ok().flatten()?.get_item(AGENT_KEY).ok().flatten()?.parse().ok()
}

#[component]
pub(super) fn AgentSelect(agent: RwSignal<Option<StartAgent>>, empty: &'static str, #[prop(optional)] allow_empty: bool) -> impl IntoView {
    view! {
        <select aria-label="Agent" on:change=move |ev| agent.set(event_target_value(&ev).parse().ok())
            prop:value=move || agent.get().map(|a| a.as_str()).unwrap_or("")>
            <option value="" disabled=!allow_empty>{empty}</option>
            {StartAgent::ALL.iter().map(|a| view! { <option value=a.as_str()>{a.as_str()}</option> }).collect_view()}
        </select>
    }
}

/// How to start an agent session for this card (it then becomes the
/// session's card).
#[component]
fn StartBox(state: DeskState, node: RwSignal<Node>) -> impl IntoView {
    let id = node.with_untracked(|n| n.id);
    let agent = RwSignal::new(remembered_agent());
    Effect::new(move |_| {
        if let (Some(a), Ok(Some(ls))) = (agent.get(), window().local_storage()) {
            let _ = ls.set_item(AGENT_KEY, a.as_str());
        }
    });
    // the directory of a connected session card, if there is one
    let dir = move || {
        let others: Vec<i64> = state.edges.with(|m| {
            m.values()
                .filter_map(|e| if e.from == id { Some(e.to) } else if e.to == id { Some(e.from) } else { None })
                .collect()
        });
        others.into_iter().find_map(|o| {
            let n = state.node(o)?.get();
            state.session_of(&n)?.cwd
        })
    };
    let command = move || {
        let a = agent.get()?;
        let start = format!("nomd start {id} --agent {a}");
        Some(match dir() {
            Some(d) => format!("cd {} && {start}", crate::util::sh_quote(&d)),
            None => start,
        })
    };
    view! {
        <div class="start-box">
            <span class="field-label">"Start an agent session"</span>
            <div class="start-row">
                <AgentSelect agent empty="agent…" />
                {move || match command() {
                    Some(c) => {
                        view! {
                            <div class="resume">
                                <code>{c.clone()}</code>
                                <crate::util::CopyButton text=c />
                            </div>
                        }
                            .into_any()
                    }
                    None => view! { <span class="muted small">"Pick the agent to start."</span> }.into_any(),
                }}
            </div>
            <p class="muted small">
                "Run it in the project's directory. The card becomes the session's card and is set to doing. "
                "You can also drag a running session from the Sessions list onto this card."
            </p>
        </div>
    }
}

/// "Move to desk…": through a desk link to that desk if this desk has one,
/// else the card's connections are only remembered.
#[component]
fn MoveBox(state: DeskState, node: RwSignal<Node>) -> impl IntoView {
    let id = node.with_untracked(|n| n.id);
    let desks = move || {
        let here = state.desk_id;
        state.desks.with(|m| m.values().filter(|d| d.id != here).map(|d| (d.id, d.name.clone())).collect::<Vec<_>>())
    };
    let move_to = move |ev: leptos::ev::Event| {
        let Ok(desk) = event_target_value(&ev).parse::<i64>() else { return };
        let name = state.desks.with_untracked(|m| m.get(&desk).map(|d| d.name.clone())).unwrap_or_default();
        let title = node.with_untracked(|n| n.title.clone());
        spawn_local(async move {
            match api::move_to_desk(id, desk).await {
                Ok(_) => {
                    state.remove_node(id);
                    state.refresh_desks();
                    state.show_notice(format!("Moved \u{201c}{title}\u{201d} to {name}"));
                }
                Err(e) => state.show_error(e.to_string()),
            }
        });
    };
    view! {
        <label class="move-box">
            "Move to desk"
            <select on:change=move_to prop:value="">
                <option value="" disabled selected>"choose a desk…"</option>
                {move || desks().into_iter().map(|(id, name)| view! { <option value=id.to_string()>{name}</option> }).collect_view()}
            </select>
        </label>
    }
}

/// Connections to cards on other desks, remembered when one of them moved;
/// they come back when both are on one desk again.
#[component]
fn RemoteLinks(state: DeskState, node: RwSignal<Node>) -> impl IntoView {
    let id = node.with_untracked(|n| n.id);
    // reload when the card changes, or cards move between desks
    let links = LocalResource::new(move || {
        node.with(|n| n.version);
        state.desks.track();
        api::remote_links(id)
    });
    let forget = move |link: i64| {
        spawn_local(async move {
            match api::forget_remote_link(link).await {
                Ok(()) => links.refetch(),
                Err(e) => state.show_error(e.to_string()),
            }
        });
    };
    move || {
        let list = links.get().and_then(Result::ok).unwrap_or_default();
        (!list.is_empty()).then(|| view! {
            <div class="remote-links">
                <span class="field-label">"Connections on other desks"</span>
                <ul>
                    {list.into_iter().map(|l| {
                        let verb = match (l.kind, l.outgoing) {
                            (EdgeKind::DependsOn, true) => "depends on",
                            (EdgeKind::DependsOn, false) => "is needed by",
                            (EdgeKind::RelatesTo, _) => "relates to",
                        };
                        let link = l.id;
                        view! {
                            <li>
                                <span class="muted small">{verb}</span>
                                " "
                                <a href=format!("/node/{}", l.node_id)>{l.title}</a>
                                <span class="muted small">{format!(" ({})", l.desk)}</span>
                                <button
                                    type="button"
                                    class="link small"
                                    title="Forget: it will not come back when the cards meet again"
                                    on:click=move |_| forget(link)
                                >
                                    "×"
                                </button>
                            </li>
                        }
                    }).collect_view()}
                </ul>
            </div>
        })
    }
}
