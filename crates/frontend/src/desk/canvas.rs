//! The desk canvas: pan & zoom, nodes, edges, dragging and connecting.

use super::{
    geom,
    state::{DeskState, Selection},
};
use crate::api;
use leptos::{ev, html, prelude::*, task::spawn_local};
use nomd_common::{
    api::{EdgeKind, NewEdge, NewNode, Node, NodeKind, NodeStatus, UpdateNode},
};
use serde::{Deserialize, Serialize};
use wasm_bindgen::JsCast;
use web_sys::Element;

const MIN_ZOOM: f64 = 0.2;
const MAX_ZOOM: f64 = 2.5;

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
pub struct Viewport {
    pub px: f64,
    pub py: f64,
    pub zoom: f64,
}

impl Viewport {
    pub fn from_saved(json: &str) -> Option<Self> {
        let viewport: Self = serde_json::from_str(json).ok()?;
        (MIN_ZOOM..=MAX_ZOOM).contains(&viewport.zoom).then_some(viewport)
    }
}

impl Default for Viewport {
    fn default() -> Self {
        Self { px: 40.0, py: 40.0, zoom: 1.0 }
    }
}

#[derive(Clone, Debug)]
enum Gesture {
    None,
    /// `moved`: more than a click (a click on the canvas deselects)
    Pan { sx: f64, sy: f64, px: f64, py: f64, moved: bool },
    /// `cx`/`cy`: where the press was (screen); not `moved`: a click, which selects
    Drag { id: i64, origins: Vec<(i64, f64, f64)>, sx: f64, sy: f64, cx: f64, cy: f64, moved: bool },
    Connect { from: i64 },
    Resize { id: i64, sx: f64, sy: f64, cx: f64, cy: f64, w: f64, h: f64, moved: bool },
}

/// How far (px) the pointer may move for a press to still be a click
const CLICK_SLOP: f64 = 4.0;

/// Smallest card size when resizing (world units)
const MIN_W: f64 = 120.0;
const MIN_H: f64 = 72.0;
/// Session cards have one more fixed row (machine · branch)
const MIN_H_SESSION: f64 = 92.0;

fn closest(target: &Element, selector: &str) -> Option<Element> {
    target.closest(selector).ok().flatten()
}

fn id_attr(el: &Element, attr: &str) -> Option<i64> {
    el.get_attribute(attr)?.parse().ok()
}

pub fn confirm_delete_node(state: DeskState, id: i64) {
    let Some(node) = state.node(id) else { return };
    let message = node.with_untracked(|n| {
        if let Some(desk) = n.target_desk_id {
            state.desks.with_untracked(|desks| {
                let name = desks.get(&desk).map_or(&n.title, |d| &d.name);
                format!("Remove the desk link to \"{name}\"?")
            })
        } else {
            format!("Delete \"{}\"?", n.title)
        }
    });
    if !window().confirm_with_message(&message).unwrap_or(false) {
        return;
    }
    spawn_local(async move {
        match api::delete_node(id).await {
            Ok(()) => state.remove_node(id),
            Err(e) => state.show_error(e.to_string()),
        }
    });
}

/// Delete a connection (also from other views, via the change feed).
pub fn delete_edge(state: DeskState, id: i64) {
    spawn_local(async move {
        match api::delete_edge(id).await {
            Ok(()) => state.remove_edge(id),
            Err(e) => state.show_error(e.to_string()),
        }
    });
}

/// Create a node centered on the given world position and select it.
pub fn create_node_at(state: DeskState, x: f64, y: f64) {
    let x = x - nomd_common::api::DEFAULT_NODE_W / 2.0;
    spawn_local(new_task(state, x, y, None));
}

/// A new task with its top-left corner at `x` and its middle at `y`,
/// optionally connected from another node; it is selected with its title
/// ready to be typed over.
async fn new_task(state: DeskState, x: f64, y: f64, from: Option<(i64, EdgeKind)>) {
    let new = NewNode {
        kind: NodeKind::Task,
        title: "New task".into(),
        x: x.round(),
        y: (y - nomd_common::api::DEFAULT_NODE_H / 2.0).round(),
        ..Default::default()
    };
    let n = match api::create_node(state.desk_id, new).await {
        Ok(n) => n,
        Err(e) => return state.show_error(e.to_string()),
    };
    let id = n.id;
    state.upsert_node(n);
    if let Some((from, kind)) = from {
        match api::create_edge(state.desk_id, NewEdge { from, to: id, kind }).await {
            Ok(e) => state.upsert_edge(e),
            Err(e) => state.show_error(e.to_string()),
        }
    }
    state.fresh.set(Some(id));
    state.selection.set(Selection::Node(id));
}

#[component]
pub fn Canvas(
    state: DeskState,
    viewport: RwSignal<Viewport>,
    connect_kind: RwSignal<EdgeKind>,
) -> impl IntoView {
    let canvas_ref = NodeRef::<html::Div>::new();
    let gesture = StoredValue::new(Gesture::None);
    // world position of the pointer while connecting
    let connect_line = RwSignal::new(None::<(i64, (f64, f64))>);

    let to_world = move |cx: i32, cy: i32| -> (f64, f64) {
        let Some(el) = canvas_ref.get_untracked() else { return (0.0, 0.0) };
        let r = el.get_bounding_client_rect();
        let v = viewport.get_untracked();
        (
            (cx as f64 - r.left() - v.px) / v.zoom,
            (cy as f64 - r.top() - v.py) / v.zoom,
        )
    };

    let on_pointerdown = move |ev: ev::PointerEvent| {
        if ev.button() != 0 {
            return;
        }
        let Some(target) = ev.target().and_then(|t| t.dyn_into::<Element>().ok()) else { return };
        if closest(&target, "input, textarea, select, button, a").is_some() {
            return;
        }
        let (wx, wy) = to_world(ev.client_x(), ev.client_y());

        let g = if let Some(r) = closest(&target, "[data-resize]") {
            let Some(id) = id_attr(&r, "data-resize") else { return };
            let Some(node) = state.node(id) else { return };
            let node = node.get_untracked();
            let (cx, cy) = (ev.client_x() as f64, ev.client_y() as f64);
            Gesture::Resize { id, sx: wx, sy: wy, cx, cy, w: node.w, h: node.h, moved: false }
        } else if let Some(h) = closest(&target, "[data-handle]") {
            let Some(from) = id_attr(&h, "data-handle") else { return };
            connect_line.set(Some((from, (wx, wy))));
            Gesture::Connect { from }
        } else if let Some(n) = closest(&target, "[data-node]") {
            let Some(id) = id_attr(&n, "data-node") else { return };
            let selection = state.selection.get_untracked();
            let ids = if selection.cards().contains(&id) { selection.cards() } else { &[id] };
            let origins = ids.iter().filter_map(|&id| {
                state.node(id).and_then(|node| node.with_untracked(|n| {
                    (!state.hidden(n)).then_some((id, n.x, n.y))
                }))
            }).collect();
            let (cx, cy) = (ev.client_x() as f64, ev.client_y() as f64);
            Gesture::Drag { id, origins, sx: wx, sy: wy, cx, cy, moved: false }
        } else if let Some(e) = closest(&target, "[data-edge]") {
            if let Some(id) = id_attr(&e, "data-edge") {
                state.selection.set(Selection::Edge(id));
            }
            return;
        } else {
            // deselecting waits for the release: dragging the desk keeps the selection
            let v = viewport.get_untracked();
            Gesture::Pan { sx: ev.client_x() as f64, sy: ev.client_y() as f64, px: v.px, py: v.py, moved: false }
        };

        ev.prevent_default();
        if let Some(el) = canvas_ref.get_untracked() {
            let _ = el.set_pointer_capture(ev.pointer_id());
        }
        gesture.set_value(g);
    };

    let on_pointermove = move |ev: ev::PointerEvent| match gesture.get_value() {
        Gesture::None => {}
        Gesture::Pan { sx, sy, px, py, moved } => {
            let (dx, dy) = (ev.client_x() as f64 - sx, ev.client_y() as f64 - sy);
            if !moved {
                if dx.hypot(dy) < CLICK_SLOP {
                    return;
                }
                gesture.set_value(Gesture::Pan { sx, sy, px, py, moved: true });
            }
            viewport.update(|v| {
                v.px = px + ev.client_x() as f64 - sx;
                v.py = py + ev.client_y() as f64 - sy;
            });
        }
        Gesture::Drag { id, origins, sx, sy, cx, cy, moved } => {
            if !moved {
                if (ev.client_x() as f64 - cx).hypot(ev.client_y() as f64 - cy) < CLICK_SLOP {
                    return;
                }
                state.dragging.set(origins.iter().map(|&(id, _, _)| id).collect());
            }
            let (wx, wy) = to_world(ev.client_x(), ev.client_y());
            let (dx, dy) = ((wx - sx).round(), (wy - sy).round());
            for &(id, x, y) in &origins {
                if let Some(sig) = state.node(id) {
                    sig.update(|n| {
                        n.x = x + dx;
                        n.y = y + dy;
                    });
                }
            }
            let target = state.dragging.with_untracked(|ids| drop_target_at(state, wx, wy, ids));
            if state.drop_target.get_untracked() != target {
                state.drop_target.set(target);
            }
            if !moved {
                gesture.set_value(Gesture::Drag { id, origins, sx, sy, cx, cy, moved: true });
            }
        }
        Gesture::Connect { from } => {
            connect_line.set(Some((from, to_world(ev.client_x(), ev.client_y()))));
        }
        Gesture::Resize { id, sx, sy, cx, cy, w, h, moved } => {
            let Some(sig) = state.node(id) else { return };
            if !moved {
                if (ev.client_x() as f64 - cx).hypot(ev.client_y() as f64 - cy) < CLICK_SLOP {
                    return;
                }
                state.dragging.set(vec![id]);
                gesture.set_value(Gesture::Resize { id, sx, sy, cx, cy, w, h, moved: true });
            }
            let (wx, wy) = to_world(ev.client_x(), ev.client_y());
            sig.update(|n| {
                n.w = (w + wx - sx).round().max(MIN_W);
                let min_h = if n.session_id.is_some() { MIN_H_SESSION } else { MIN_H };
                n.h = (h + wy - sy).round().max(min_h);
            });
        }
    };

    let on_pointerup = move |ev: ev::PointerEvent| {
        let g = gesture.get_value();
        gesture.set_value(Gesture::None);
        match g {
            Gesture::Drag { id, origins, moved: true, .. } => {
                let (wx, wy) = to_world(ev.client_x(), ev.client_y());
                let target = (ev.type_() == "pointerup")
                    .then(|| state.dragging.with_untracked(|ids| drop_target_at(state, wx, wy, ids)))
                    .flatten();
                state.drop_target.set(None);
                state.dragging.set(Vec::new());
                if let Some(target) = target {
                    if state.node(target).is_some_and(|n| n.with_untracked(|n| n.kind == NodeKind::Portal)) {
                        move_through(state, origins.into_iter().map(|(id, _, _)| id).collect(), target);
                    } else {
                        merge_session_card(state, id, target);
                    }
                } else {
                    for (id, _, _) in origins {
                        if let Some(node) = state.node(id) {
                            let upd = node.with_untracked(|n| UpdateNode {
                                x: Some(n.x), y: Some(n.y), ..Default::default()
                            });
                            save_geometry(state, id, upd);
                        }
                    }
                }
            }
            Gesture::Resize { id, moved: true, .. } => {
                state.dragging.set(Vec::new());
                if let Some(node) = state.node(id) {
                    let upd = node.with_untracked(|n| UpdateNode {
                        w: Some(n.w), h: Some(n.h), ..Default::default()
                    });
                    save_geometry(state, id, upd);
                }
            }
            Gesture::Connect { from } => {
                connect_line.set(None);
                let under = document().element_from_point(ev.client_x() as f32, ev.client_y() as f32);
                let target = under
                    .as_ref()
                    .and_then(|el| closest(el, "[data-node]"))
                    .and_then(|el| id_attr(&el, "data-node"));
                // dropped on empty canvas: a new card there, connected
                let on_canvas = under.as_ref().is_some_and(|el| {
                    closest(el, ".canvas").is_some() && closest(el, "[data-node], [data-edge]").is_none()
                });
                if target.is_none() && on_canvas {
                    let (wx, wy) = to_world(ev.client_x(), ev.client_y());
                    spawn_local(new_task(state, wx, wy, Some((from, connect_kind.get_untracked()))));
                }
                if let Some(to) = target.filter(|to| *to != from) {
                    let kind = connect_kind.get_untracked();
                    spawn_local(async move {
                        match api::create_edge(state.desk_id, NewEdge { from, to, kind }).await {
                            Ok(e) => {
                                let id = e.id;
                                state.upsert_edge(e);
                                state.selection.set(Selection::Edge(id));
                            }
                            Err(e) => state.show_error(e.to_string()),
                        }
                    });
                }
            }
            Gesture::Pan { moved: false, .. } => state.selection.set(Selection::None),
            Gesture::Drag { id, moved: false, .. } if ev.shift_key() && ev.type_() == "pointerup" => {
                let mut ids = state.selection.get_untracked().cards().to_vec();
                if ids.contains(&id) {
                    ids.retain(|&card| card != id);
                } else {
                    ids.push(id);
                }
                state.selection.set(Selection::from_cards(ids));
            }
            Gesture::Drag { id, moved: false, .. } | Gesture::Resize { id, moved: false, .. }
                if ev.type_() == "pointerup" => {
                state.selection.set(Selection::Node(id));
            }
            _ => {}
        }
    };

    let navigate = leptos_router::hooks::use_navigate();
    let on_dblclick = move |ev: ev::MouseEvent| {
        if ev.shift_key() {
            return;
        }
        // not `ev.target()`: the pointer capture of the first click makes that the canvas
        let Some(target) = document().element_from_point(ev.client_x() as f32, ev.client_y() as f32) else {
            return;
        };
        // a portal opens the desk it leads to
        if let Some(desk) = closest(&target, "[data-node]")
            .and_then(|el| id_attr(&el, "data-node"))
            .and_then(|id| state.node(id))
            .and_then(|n| n.with_untracked(|n| n.target_desk_id))
        {
            navigate(&format!("/desk/{desk}"), Default::default());
            return;
        }
        if closest(&target, "[data-node], [data-edge]").is_some() {
            return;
        }
        let (x, y) = to_world(ev.client_x(), ev.client_y());
        create_node_at(state, x, y);
    };

    // Del acts on the selection unless typing in a field.
    let keys = window_event_listener(ev::keydown, move |ev| {
        if ev.key() != "Delete" || ev.repeat() {
            return;
        }
        let typing = ev
            .target()
            .and_then(|t| t.dyn_into::<Element>().ok())
            .is_some_and(|el| closest(&el, "input, textarea, select, [contenteditable]").is_some());
        if typing {
            return;
        }
        match state.selection.get_untracked() {
            Selection::Node(id) => {
                ev.prevent_default();
                confirm_delete_node(state, id);
            }
            Selection::Edge(id) => {
                ev.prevent_default();
                delete_edge(state, id);
            }
            Selection::None | Selection::Sessions | Selection::Group(_) => {}
        }
    });
    on_cleanup(move || keys.remove());

    let on_wheel = move |ev: ev::WheelEvent| {
        ev.prevent_default();
        let Some(el) = canvas_ref.get_untracked() else { return };
        let r = el.get_bounding_client_rect();
        let (sx, sy) = (ev.client_x() as f64 - r.left(), ev.client_y() as f64 - r.top());
        viewport.update(|v| {
            let zoom = (v.zoom * (-ev.delta_y() * 0.0015).exp()).clamp(MIN_ZOOM, MAX_ZOOM);
            // keep the point under the cursor fixed
            v.px = sx - (sx - v.px) * zoom / v.zoom;
            v.py = sy - (sy - v.py) * zoom / v.zoom;
            v.zoom = zoom;
        });
    };

    // a session dragged from the inbox or the session list onto an empty
    // spot of the desk: a card for it there (cards that take it handle the
    // drop themselves)
    let session_drag_over = move |ev: &ev::DragEvent| -> bool {
        let carries = ev.data_transfer().is_some_and(|d| d.types().includes(&SESSION_DRAG.into(), 0));
        let on_card = ev
            .target()
            .and_then(|t| t.dyn_into::<Element>().ok())
            .is_some_and(|el| closest(&el, "[data-node]").is_some());
        carries && !on_card && !ev.default_prevented()
    };
    let on_dragover = move |ev: ev::DragEvent| {
        if session_drag_over(&ev) {
            ev.prevent_default();
            if let Some(d) = ev.data_transfer() {
                d.set_drop_effect("link");
            }
        }
    };
    let on_drop = move |ev: ev::DragEvent| {
        if !session_drag_over(&ev) {
            return;
        }
        let Some(sid) = ev.data_transfer().and_then(|d| d.get_data(SESSION_DRAG).ok()).and_then(|v| v.parse::<i64>().ok()) else { return };
        ev.prevent_default();
        let Some(title) = state.sessions.with_untracked(|m| m.get(&sid).map(|s| s.display_title())) else { return };
        let (x, y) = to_world(ev.client_x(), ev.client_y());
        let (x, y) = (x - nomd_common::api::DEFAULT_NODE_W / 2.0, y - nomd_common::api::DEFAULT_NODE_H / 2.0);
        super::session::place_at(state, sid, title, x, y);
    };

    let transform = move || {
        let v = viewport.get();
        format!("translate({}px, {}px) scale({})", v.px, v.py, v.zoom)
    };
    let grid = move || {
        let v = viewport.get();
        let size = 24.0 * v.zoom;
        format!(
            "background-size: {size}px {size}px; background-position: {}px {}px",
            v.px, v.py
        )
    };

    view! {
        <div
            class="canvas"
            node_ref=canvas_ref
            style=grid
            on:pointerdown=on_pointerdown
            on:pointermove=on_pointermove
            on:pointerup=on_pointerup
            on:pointercancel=on_pointerup
            on:dblclick=on_dblclick
            on:wheel=on_wheel
            on:dragover=on_dragover
            on:drop=on_drop
        >
            <div class="layer" style:transform=transform>
                <svg class="edges">
                    <defs>
                        <marker
                            id="arrow"
                            viewBox="0 0 10 10"
                            refX="9"
                            refY="5"
                            markerWidth="7"
                            markerHeight="7"
                            orient="auto-start-reverse"
                        >
                            <path d="M 0 0 L 10 5 L 0 10 z" />
                        </marker>
                    </defs>
                    <For
                        each=move || state.edges.get().into_values()
                        key=|e| (e.id, e.from, e.to, e.kind)
                        children=move |e| view! { <EdgeLine state edge=e /> }
                    />
                    {move || {
                        connect_line
                            .get()
                            .and_then(|(from, to)| {
                                let n = state.node(from)?.get();
                                let (x1, y1) = geom::border_towards(&n, to);
                                Some(
                                    view! {
                                        <line
                                            class="edge preview"
                                            x1=x1
                                            y1=y1
                                            x2=to.0
                                            y2=to.1
                                            marker-end="url(#arrow)"
                                        />
                                    },
                                )
                            })
                    }}
                </svg>
                <For
                    each=move || state.nodes.get().into_iter()
                    key=|(id, _)| *id
                    children=move |(_, node)| view! { <NodeCard state node /> }
                />
            </div>
        </div>
    }
}

#[component]
fn EdgeLine(state: DeskState, edge: nomd_common::api::Edge) -> impl IntoView {
    let (from, to) = (edge.from, edge.to);
    let line = Memo::new(move |_| {
        let (a, b) = state.nodes.with(|m| (m.get(&from).cloned(), m.get(&to).cloned()));
        let (a, b) = (a?.get(), b?.get());
        if state.hidden(&a) || state.hidden(&b) {
            return None;
        }
        Some(geom::edge_line(&a, &b))
    });
    let selected = move || state.selection.get() == Selection::Edge(edge.id);
    let kind_class = match edge.kind {
        EdgeKind::DependsOn => "edge depends",
        EdgeKind::RelatesTo => "edge relates",
    };
    let marker = (edge.kind == EdgeKind::DependsOn).then_some("url(#arrow)");

    move || {
        line.get().map(|((x1, y1), (x2, y2))| {
            view! {
                <g data-edge=edge.id class:selected=selected>
                    <line class="edge-hit" x1=x1 y1=y1 x2=x2 y2=y2 />
                    <line class=kind_class x1=x1 y1=y1 x2=x2 y2=y2 marker-end=marker />
                </g>
            }
        })
    }
}

#[component]
pub(super) fn NodeNotes(node: RwSignal<Node>) -> impl IntoView {
    view! {
        <div class="node-preview">
            {move || node.with(|n| n.body.trim().chars().take(2000).collect::<String>())}
        </div>
    }
}

#[component]
fn NodeCard(state: DeskState, node: ArcRwSignal<Node>) -> impl IntoView {
    let node = RwSignal::from(node);
    let id = node.with_untracked(|n| n.id);
    let session_drop = RwSignal::new(false);

    let style = move || {
        node.with(|n| {
            let mut s = format!(
                "left: {}px; top: {}px; width: {}px; height: {}px;",
                n.x, n.y, n.w, n.h
            );
            if let Some(c) = &n.color {
                s.push_str(&format!(" --node-color: {c};"));
            }
            s
        })
    };
    let status = move || node.with(|n| n.status);
    let work = super::work::card_status(state, node);
    let work_text = move || work.with(|w| w.as_ref().map(super::work::CardStatus::describe));

    view! {
        <div
            class="node"
            data-node=id
            data-work=move || work.with(|w| w.as_ref().and_then(super::work::CardStatus::tint))
            title=work_text
            class:selected=move || state.selection.with(|selection| selection.cards().contains(&id))
            class:dragging=move || state.dragging.with(|ids| ids.contains(&id))
            class:done=move || status() == NodeStatus::Done
            class:note=move || node.with(|n| n.kind == NodeKind::Note)
            class:session=move || node.with(|n| n.session_id.is_some())
            class:session-drop=move || session_drop.get()
            on:dragover=move |ev: ev::DragEvent| {
                // a session from the inbox, over a card that can take it
                let takes = node.with_untracked(|n| n.session_id.is_none() && n.kind != NodeKind::Portal);
                let carries = ev.data_transfer().is_some_and(|d| d.types().includes(&SESSION_DRAG.into(), 0));
                if takes && carries {
                    ev.prevent_default();
                    session_drop.set(true);
                }
            }
            on:dragleave=move |_| session_drop.set(false)
            on:drop=move |ev: ev::DragEvent| {
                session_drop.set(false);
                let Some(sid) = ev.data_transfer().and_then(|d| d.get_data(SESSION_DRAG).ok()).and_then(|v| v.parse::<i64>().ok()) else { return };
                ev.prevent_default();
                spawn_local(async move {
                    let upd = UpdateNode { session: Some(sid), ..Default::default() };
                    match api::update_node(id, upd).await {
                        Ok(n) => {
                            state.upsert_node(n);
                            state.selection.set(Selection::Node(id));
                        }
                        Err(e) => state.show_error(e.to_string()),
                    }
                });
            }
            class:portal=move || node.with(|n| n.kind == NodeKind::Portal)
            class:drop-target=move || state.drop_target.get() == Some(id)
            class:filtered=move || node.with(|n| state.hidden(n))
            class:put-away=move || node.with(|n| n.hidden)
            style=style
        >
            // the tint of the card, in words
            <span class="sr-only">{work_text}</span>
            {move || {
                if node.with(|n| n.session_id.is_some()) {
                    view! { <super::session::SessionCardBody state node /> }.into_any()
                } else if let Some(desk) = node.with(|n| n.target_desk_id) {
                    view! { <PortalBody state node desk /> }.into_any()
                } else {
                    view! {
                        <div class="node-head">
                            <span class=move || format!("pill status-{}", status())>{move || status().as_str()}</span>
                            {move || {
                                let k = node.with(|n| n.kind);
                                matches!(k, NodeKind::Bug | NodeKind::Feature)
                                    .then(|| view! { <span class=format!("pill kind kind-{k}")>{k.as_str()}</span> })
                            }}
                        </div>
                        <div class="node-title">{move || node.with(|n| n.title.clone())}</div>
                        <NodeNotes node />
                    }
                        .into_any()
                }
            }}
            <super::refs::RefChips state node_id=id />
            <div class="handle" data-handle=id title="Drag to another node to connect"></div>
            <div class="resize" data-resize=id title="Drag to resize"></div>
        </div>
    }
}

/// Drag data of a session dragged from the inbox or the session list onto
/// the desk or a card.
pub const SESSION_DRAG: &str = "application/x-nomd-session";

fn save_geometry(state: DeskState, id: i64, upd: UpdateNode) {
    spawn_local(async move {
        match api::update_node(id, upd).await {
            Ok(n) => state.upsert_node(n),
            Err(e) => {
                state.show_error(e.to_string());
                restore_node(state, id).await;
            }
        }
    });
}

async fn restore_node(state: DeskState, id: i64) {
    if let Ok(n) = api::get_node(id).await
        && let Some(sig) = state.node(id)
    {
        sig.set(n);
    }
}

/// A group can go through a portal if all its members are transferable.
fn drop_target_at(state: DeskState, x: f64, y: f64, dragged: &[i64]) -> Option<i64> {
    if dragged.is_empty() || dragged.iter().any(|&id| {
        state.node(id).is_none_or(|n| n.with_untracked(|n| n.kind == NodeKind::Portal))
    }) {
        return None;
    }
    let session_card = dragged.len() == 1
        && state.node(dragged[0])?.with_untracked(|n| n.kind == NodeKind::Session);
    state.nodes.with_untracked(|m| {
        m.values().rev().find_map(|n| {
            n.with_untracked(|n| {
                let takes = n.kind == NodeKind::Portal
                    || (session_card && n.session_id.is_none() && n.kind != NodeKind::Session);
                (!dragged.contains(&n.id)
                    && takes
                    && !state.hidden(n)
                    && x >= n.x
                    && x <= n.x + n.w
                    && y >= n.y
                    && y <= n.y + n.h)
                    .then_some(n.id)
            })
        })
    })
}

/// A session card dropped on a card: that card takes the session over, the
/// session card is merged into it. On failure it goes back to where the
/// server has it.
fn merge_session_card(state: DeskState, id: i64, target: i64) {
    let Some(session) = state.node(id).and_then(|n| n.with_untracked(|n| n.session_id)) else { return };
    spawn_local(async move {
        let upd = UpdateNode { session: Some(session), ..Default::default() };
        match api::update_node(target, upd).await {
            Ok(n) => {
                state.remove_node(id);
                state.upsert_node(n);
                state.selection.set(Selection::Node(target));
            }
            Err(e) => {
                state.show_error(e.to_string());
                restore_node(state, id).await;
            }
        }
    });
}

/// Move the selection through a portal in one request.
fn move_through(state: DeskState, ids: Vec<i64>, portal: i64) {
    let desk = state
        .node(portal)
        .and_then(|p| p.with_untracked(|p| p.target_desk_id))
        .and_then(|d| state.desks.with_untracked(|m| m.get(&d).map(|d| d.name.clone())))
        .unwrap_or_else(|| "the other desk".into());
    spawn_local(async move {
        let count = ids.len();
        match api::move_nodes(ids.clone(), portal).await {
            Ok(_) => {
                for id in ids {
                    state.remove_node(id);
                }
                state.refresh_desks();
                let label = if count == 1 { "card" } else { "cards" };
                state.show_notice(format!("Moved {count} {label} to {desk}"));
            }
            Err(e) => {
                state.show_error(e.to_string());
                for id in ids {
                    restore_node(state, id).await;
                }
            }
        }
    });
}

/// A card standing for another desk: its name and how many cards are there.
#[component]
fn PortalBody(state: DeskState, node: RwSignal<Node>, desk: i64) -> impl IntoView {
    let info = move || state.desks.with(|m| m.get(&desk).map(|d| (d.name.clone(), d.cards.unwrap_or(0))));
    let name = move || info().map(|(n, _)| n).unwrap_or_else(|| node.with(|n| n.title.clone()));
    let cards = move || match info().map(|(_, c)| c) {
        Some(1) => "1 card".to_string(),
        Some(c) => format!("{c} cards"),
        None => String::new(),
    };
    view! {
        <div class="portal-body" title="Drop cards here to move them to this desk; double-click to open it">
            <span class="portal-icon">"⇢"</span>
            <div>
                <div class="node-title">{name}</div>
                <div class="muted small">{cards}</div>
            </div>
        </div>
    }
}
