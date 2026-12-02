//! The desk canvas: pan & zoom, nodes, edges, dragging and connecting.

use super::{
    geom,
    state::{DeskState, Selection},
};
use crate::api;
use leptos::{ev, html, prelude::*, task::spawn_local};
use nomd_common::{
    api::{EdgeKind, NewEdge, NewNode, Node, NodeKind, NodeStatus, UpdateNode},
    desk::blocked_by_dependencies,
};
use std::collections::HashSet;
use wasm_bindgen::JsCast;
use web_sys::Element;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    pub px: f64,
    pub py: f64,
    pub zoom: f64,
}

impl Default for Viewport {
    fn default() -> Self {
        Self { px: 40.0, py: 40.0, zoom: 1.0 }
    }
}

#[derive(Clone, Copy, Debug)]
enum Gesture {
    None,
    Pan { sx: f64, sy: f64, px: f64, py: f64 },
    Drag { id: i64, off_x: f64, off_y: f64, moved: bool },
    Connect { from: i64 },
    Resize { id: i64, sx: f64, sy: f64, w: f64, h: f64, moved: bool },
}

/// Smallest card size when resizing (world units)
const MIN_W: f64 = 120.0;
const MIN_H: f64 = 56.0;

fn closest(target: &Element, selector: &str) -> Option<Element> {
    target.closest(selector).ok().flatten()
}

fn id_attr(el: &Element, attr: &str) -> Option<i64> {
    el.get_attribute(attr)?.parse().ok()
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

/// Create a node at the given world position and select it.
pub fn create_node_at(state: DeskState, x: f64, y: f64) {
    spawn_local(async move {
        let new = NewNode {
            kind: NodeKind::Task,
            title: "New task".into(),
            x: (x - nomd_common::api::DEFAULT_NODE_W / 2.0).round(),
            y: (y - nomd_common::api::DEFAULT_NODE_H / 2.0).round(),
            ..Default::default()
        };
        match api::create_node(state.desk_id, new).await {
            Ok(n) => {
                let id = n.id;
                state.upsert_node(n);
                state.selection.set(Selection::Node(id));
            }
            Err(e) => state.show_error(e.to_string()),
        }
    });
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

    let blocked = Memo::new(move |_| {
        let nodes: Vec<Node> = state.nodes.with(|m| m.values().map(|s| s.get()).collect());
        state.edges.with(|e| blocked_by_dependencies(&nodes, e.values()))
    });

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
            state.selection.set(Selection::Node(id));
            Gesture::Resize { id, sx: wx, sy: wy, w: node.w, h: node.h, moved: false }
        } else if let Some(h) = closest(&target, "[data-handle]") {
            let Some(from) = id_attr(&h, "data-handle") else { return };
            connect_line.set(Some((from, (wx, wy))));
            Gesture::Connect { from }
        } else if let Some(n) = closest(&target, "[data-node]") {
            let Some(id) = id_attr(&n, "data-node") else { return };
            let Some(node) = state.node(id) else { return };
            let node = node.get_untracked();
            state.selection.set(Selection::Node(id));
            Gesture::Drag { id, off_x: wx - node.x, off_y: wy - node.y, moved: false }
        } else if let Some(e) = closest(&target, "[data-edge]") {
            if let Some(id) = id_attr(&e, "data-edge") {
                state.selection.set(Selection::Edge(id));
            }
            return;
        } else {
            state.selection.set(Selection::None);
            let v = viewport.get_untracked();
            Gesture::Pan { sx: ev.client_x() as f64, sy: ev.client_y() as f64, px: v.px, py: v.py }
        };

        ev.prevent_default();
        if let Some(el) = canvas_ref.get_untracked() {
            let _ = el.set_pointer_capture(ev.pointer_id());
        }
        gesture.set_value(g);
    };

    let on_pointermove = move |ev: ev::PointerEvent| match gesture.get_value() {
        Gesture::None => {}
        Gesture::Pan { sx, sy, px, py } => {
            viewport.update(|v| {
                v.px = px + ev.client_x() as f64 - sx;
                v.py = py + ev.client_y() as f64 - sy;
            });
        }
        Gesture::Drag { id, off_x, off_y, moved } => {
            let Some(sig) = state.node(id) else { return };
            if !moved {
                state.dragging.set(Some(id));
                gesture.set_value(Gesture::Drag { id, off_x, off_y, moved: true });
            }
            let (wx, wy) = to_world(ev.client_x(), ev.client_y());
            sig.update(|n| {
                n.x = (wx - off_x).round();
                n.y = (wy - off_y).round();
            });
        }
        Gesture::Connect { from } => {
            connect_line.set(Some((from, to_world(ev.client_x(), ev.client_y()))));
        }
        Gesture::Resize { id, sx, sy, w, h, moved } => {
            let Some(sig) = state.node(id) else { return };
            if !moved {
                state.dragging.set(Some(id));
                gesture.set_value(Gesture::Resize { id, sx, sy, w, h, moved: true });
            }
            let (wx, wy) = to_world(ev.client_x(), ev.client_y());
            sig.update(|n| {
                n.w = (w + wx - sx).round().max(MIN_W);
                n.h = (h + wy - sy).round().max(MIN_H);
            });
        }
    };

    let on_pointerup = move |ev: ev::PointerEvent| {
        let g = gesture.get_value();
        gesture.set_value(Gesture::None);
        match g {
            Gesture::Drag { id, moved: true, .. } | Gesture::Resize { id, moved: true, .. } => {
                state.dragging.set(None);
                let Some(sig) = state.node(id) else { return };
                let n = sig.get_untracked();
                let upd = if matches!(g, Gesture::Resize { .. }) {
                    UpdateNode { w: Some(n.w), h: Some(n.h), ..Default::default() }
                } else {
                    UpdateNode { x: Some(n.x), y: Some(n.y), ..Default::default() }
                };
                spawn_local(async move {
                    match api::update_node(id, upd).await {
                        Ok(n) => state.upsert_node(n),
                        Err(e) => {
                            state.show_error(e.to_string());
                            if let Ok(n) = api::get_node(id).await {
                                // force the server position/size back in
                                if let Some(sig) = state.node(id) {
                                    sig.set(n);
                                }
                            }
                        }
                    }
                });
            }
            Gesture::Connect { from } => {
                connect_line.set(None);
                let target = document()
                    .element_from_point(ev.client_x() as f32, ev.client_y() as f32)
                    .and_then(|el| closest(&el, "[data-node]"))
                    .and_then(|el| id_attr(&el, "data-node"));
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
            _ => {}
        }
    };

    let on_dblclick = move |ev: ev::MouseEvent| {
        let Some(target) = ev.target().and_then(|t| t.dyn_into::<Element>().ok()) else { return };
        if closest(&target, "[data-node], [data-edge]").is_some() {
            return;
        }
        let (x, y) = to_world(ev.client_x(), ev.client_y());
        create_node_at(state, x, y);
    };

    // Del removes the selected connection, unless typing in a field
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
        if let Selection::Edge(id) = state.selection.get_untracked() {
            ev.prevent_default();
            delete_edge(state, id);
        }
    });
    on_cleanup(move || keys.remove());

    let on_wheel = move |ev: ev::WheelEvent| {
        ev.prevent_default();
        let Some(el) = canvas_ref.get_untracked() else { return };
        let r = el.get_bounding_client_rect();
        let (sx, sy) = (ev.client_x() as f64 - r.left(), ev.client_y() as f64 - r.top());
        viewport.update(|v| {
            let zoom = (v.zoom * (-ev.delta_y() * 0.0015).exp()).clamp(0.2, 2.5);
            // keep the point under the cursor fixed
            v.px = sx - (sx - v.px) * zoom / v.zoom;
            v.py = sy - (sy - v.py) * zoom / v.zoom;
            v.zoom = zoom;
        });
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
                    children=move |(_, node)| view! { <NodeCard state node blocked /> }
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
fn NodeCard(state: DeskState, node: ArcRwSignal<Node>, blocked: Memo<HashSet<i64>>) -> impl IntoView {
    let node = RwSignal::from(node);
    let id = node.with_untracked(|n| n.id);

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
    let is_blocked = move || {
        blocked.with(|b| b.contains(&id)) && status() != NodeStatus::Done
    };
    let preview = move || {
        node.with(|n| n.body.trim().chars().take(2000).collect::<String>())
    };

    view! {
        <div
            class="node"
            data-node=id
            class:selected=move || state.selection.get() == Selection::Node(id)
            class:dragging=move || state.dragging.get() == Some(id)
            class:done=move || status() == NodeStatus::Done
            class:note=move || node.with(|n| n.kind == NodeKind::Note)
            class:session=move || node.with(|n| n.kind == NodeKind::Session)
            style=style
        >
            {move || {
                if node.with(|n| n.kind == NodeKind::Session) {
                    view! { <super::session::SessionCardBody state node blocked=Signal::derive(is_blocked) /> }.into_any()
                } else {
                    view! {
                        <div class="node-head">
                            <span class=move || format!("pill status-{}", status())>{move || status().as_str()}</span>
                            {move || is_blocked().then(|| view! { <span class="pill blocked">"waiting"</span> })}
                        </div>
                        <div class="node-title">{move || node.with(|n| n.title.clone())}</div>
                        <div class="node-preview">{preview}</div>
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
