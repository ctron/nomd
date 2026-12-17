//! Client-side state of one desk, kept in sync via snapshots and change events.

use leptos::prelude::*;
use nomd_common::api::{Change, ChangeEvent, Desk, DeskSnapshot, Edge, Node, NodeKind, NodeStatus, Ref, Session};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Selection {
    None,
    Node(i64),
    Group(Vec<i64>),
    Edge(i64),
    /// The panel with all sessions (shown in place of the inspector)
    Sessions,
}

impl Selection {
    pub fn cards(&self) -> &[i64] {
        match self {
            Self::Node(id) => std::slice::from_ref(id),
            Self::Group(ids) => ids,
            _ => &[],
        }
    }

    pub fn from_cards(ids: Vec<i64>) -> Self {
        match ids.as_slice() {
            [] => Self::None,
            [id] => Self::Node(*id),
            _ => Self::Group(ids),
        }
    }
}

#[derive(Clone, Copy)]
pub struct DeskState {
    pub desk_id: i64,
    pub desk: RwSignal<Option<Desk>>,
    /// One signal per node, so moving a node only re-renders that node (and its edges).
    pub nodes: RwSignal<BTreeMap<i64, ArcRwSignal<Node>>>,
    pub edges: RwSignal<BTreeMap<i64, Edge>>,
    pub refs: RwSignal<BTreeMap<i64, Ref>>,
    /// All sessions of the user (not only those on this desk)
    pub sessions: RwSignal<BTreeMap<i64, Session>>,
    pub selection: RwSignal<Selection>,
    /// Nodes being dragged locally; remote position updates for them are ignored.
    pub dragging: RwSignal<Vec<i64>>,
    pub error: RwSignal<Option<String>>,
    pub deleted: RwSignal<bool>,
    /// A node just created here: its editor selects the title for typing
    pub fresh: RwSignal<Option<i64>>,
    /// All desks of the user, with card counts (for portals)
    pub desks: RwSignal<BTreeMap<i64, Desk>>,
    desks_pending: StoredValue<bool>,
    /// A short message for the user (not an error)
    pub notice: RwSignal<Option<String>>,
    /// The portal a dragged card would be moved through on release
    pub drop_target: RwSignal<Option<i64>>,
    /// The pinned desks in the navigation bar, kept in step with this desk
    pinned: Option<crate::pinned::Pinned>,
}

impl DeskState {
    pub fn new(desk_id: i64) -> Self {
        Self {
            desk_id,
            desk: RwSignal::new(None),
            nodes: RwSignal::new(BTreeMap::new()),
            edges: RwSignal::new(BTreeMap::new()),
            refs: RwSignal::new(BTreeMap::new()),
            sessions: RwSignal::new(BTreeMap::new()),
            selection: RwSignal::new(Selection::None),
            dragging: RwSignal::new(Vec::new()),
            error: RwSignal::new(None),
            deleted: RwSignal::new(false),
            fresh: RwSignal::new(None),
            desks: RwSignal::new(BTreeMap::new()),
            desks_pending: StoredValue::new(false),
            notice: RwSignal::new(None),
            drop_target: RwSignal::new(None),
            pinned: use_context(),
        }
    }

    /// Take a newer state of this desk (name, view settings, pinned).
    pub fn set_desk(&self, d: Desk) {
        if let Some(p) = self.pinned {
            p.update(&d);
        }
        self.desk.set(Some(d));
    }

    /// Reload the desk list soon (changes elsewhere come in bursts).
    pub fn refresh_desks(&self) {
        if self.desks_pending.get_value() {
            return;
        }
        self.desks_pending.set_value(true);
        let this = *self;
        set_timeout(
            move || {
                this.desks_pending.set_value(false);
                leptos::task::spawn_local(async move {
                    if let Ok(list) = crate::api::desks().await {
                        this.desks.set(list.into_iter().map(|d| (d.id, d)).collect());
                    }
                });
            },
            std::time::Duration::from_millis(300),
        );
    }

    /// Filtered out by the desk's view settings: done cards (not portals)
    /// unless done is shown, cards put away unless hidden ones are shown.
    pub fn hidden(&self, n: &Node) -> bool {
        self.desk.with(|d| {
            let Some(d) = d else { return false };
            (d.hide_done && n.status == NodeStatus::Done && n.kind != NodeKind::Portal)
                || (n.hidden && !d.show_hidden)
        })
    }

    /// Is this node shown? (unknown nodes are not)
    pub fn visible(&self, id: i64) -> bool {
        self.nodes
            .with(|m| m.get(&id).map(|n| n.with(|n| !self.hidden(n))))
            .unwrap_or(false)
    }

    pub fn show_notice(&self, msg: impl Into<String>) {
        self.notice.set(Some(msg.into()));
    }

    pub fn node(&self, id: i64) -> Option<ArcRwSignal<Node>> {
        self.nodes.with_untracked(|m| m.get(&id).cloned())
    }

    pub fn show_error(&self, msg: impl Into<String>) {
        self.error.set(Some(msg.into()));
    }

    /// Apply a node from the server. Versions only grow, so stale copies
    /// (including echoes of our own changes) are ignored.
    pub fn upsert_node(&self, n: Node) {
        match self.node(n.id) {
            Some(sig) => {
                let cur = sig.get_untracked();
                if n.version <= cur.version {
                    return;
                }
                if self.dragging.with_untracked(|ids| ids.contains(&n.id)) {
                    sig.set(Node { x: cur.x, y: cur.y, ..n });
                } else {
                    sig.set(n);
                }
            }
            None => self.nodes.update(|m| {
                m.insert(n.id, ArcRwSignal::new(n));
            }),
        }
    }

    pub fn remove_node(&self, id: i64) {
        self.nodes.update(|m| {
            m.remove(&id);
        });
        self.edges.update(|m| m.retain(|_, e| e.from != id && e.to != id));
        self.refs.update(|m| m.retain(|_, r| r.node_id != id));
        let selection = self.selection.get_untracked();
        if selection.cards().contains(&id) {
            self.selection.set(Selection::from_cards(
                selection.cards().iter().copied().filter(|&card| card != id).collect(),
            ));
        }
    }

    pub fn upsert_edge(&self, e: Edge) {
        if self.edges.with_untracked(|m| m.get(&e.id) == Some(&e)) {
            return;
        }
        self.edges.update(|m| {
            m.insert(e.id, e);
        });
    }

    pub fn remove_edge(&self, id: i64) {
        if self.edges.with_untracked(|m| !m.contains_key(&id)) {
            return;
        }
        self.edges.update(|m| {
            m.remove(&id);
        });
        if self.selection.get_untracked() == Selection::Edge(id) {
            self.selection.set(Selection::None);
        }
    }

    /// References of one node, in creation order.
    pub fn refs_of(&self, node_id: i64) -> Vec<Ref> {
        self.refs
            .with(|m| m.values().filter(|r| r.node_id == node_id).cloned().collect())
    }

    pub fn upsert_ref(&self, r: Ref) {
        // the same, or older than what is here: the background fetch may
        // report before the response that created the reference arrives
        if self.refs.with_untracked(|m| m.get(&r.id).is_some_and(|old| *old == r || old.fetched_at > r.fetched_at)) {
            return;
        }
        self.refs.update(|m| {
            m.insert(r.id, r);
        });
    }

    pub fn remove_ref(&self, id: i64) {
        if self.refs.with_untracked(|m| m.contains_key(&id)) {
            self.refs.update(|m| {
                m.remove(&id);
            });
        }
    }

    pub fn upsert_session(&self, s: Session) {
        if self
            .sessions
            .with_untracked(|m| m.get(&s.id).is_some_and(|c| c.version >= s.version))
        {
            return;
        }
        self.sessions.update(|m| {
            m.insert(s.id, s);
        });
    }

    pub fn set_sessions(&self, list: Vec<Session>) {
        let map: BTreeMap<i64, Session> = list.into_iter().map(|s| (s.id, s)).collect();
        if self.sessions.with_untracked(|m| *m != map) {
            self.sessions.set(map);
        }
    }

    pub fn session_of(&self, node: &Node) -> Option<Session> {
        let id = node.session_id?;
        self.sessions.with(|m| m.get(&id).cloned())
    }

    pub fn apply_snapshot(&self, snap: DeskSnapshot) {
        self.set_desk(snap.desk);
        let ids: Vec<i64> = snap.nodes.iter().map(|n| n.id).collect();
        for n in snap.nodes {
            self.upsert_node(n);
        }
        let gone: Vec<i64> = self
            .nodes
            .with_untracked(|m| m.keys().filter(|id| !ids.contains(id)).copied().collect());
        for id in gone {
            self.remove_node(id);
        }
        let edges: BTreeMap<i64, Edge> = snap.edges.into_iter().map(|e| (e.id, e)).collect();
        if self.edges.with_untracked(|m| *m != edges) {
            self.edges.set(edges);
        }
        let refs: BTreeMap<i64, Ref> = snap.refs.into_iter().map(|r| (r.id, r)).collect();
        if self.refs.with_untracked(|m| *m != refs) {
            self.refs.set(refs);
        }
        let sel = self.selection.get_untracked();
        let still_there = match sel {
            Selection::None | Selection::Sessions | Selection::Group(_) => true,
            Selection::Node(id) => self.node(id).is_some(),
            Selection::Edge(id) => self.edges.with_untracked(|m| m.contains_key(&id)),
        };
        if !still_there {
            self.selection.set(Selection::None);
        }
    }

    pub fn apply(&self, ev: ChangeEvent) {
        if ev.change.desk_id().is_some_and(|d| d != self.desk_id) {
            // another desk changed: names and card counts shown on portals
            self.refresh_desks();
            return;
        }
        match ev.change {
            Change::Session(s) => self.upsert_session(*s),
            Change::SessionDeleted { id } => {
                if self.sessions.with_untracked(|m| m.contains_key(&id)) {
                    self.sessions.update(|m| {
                        m.remove(&id);
                    });
                }
            }
            Change::Desk(d) => {
                if self.desk.with_untracked(|c| c.as_ref().is_none_or(|c| d.version > c.version)) {
                    self.set_desk(d);
                }
            }
            Change::DeskDeleted { id } => {
                if let Some(p) = self.pinned {
                    p.remove(id);
                }
                self.deleted.set(true);
            }
            Change::Node(n) => self.upsert_node(n),
            Change::NodeDeleted { id, .. } => self.remove_node(id),
            Change::Edge(e) => self.upsert_edge(e),
            Change::EdgeDeleted { id, .. } => self.remove_edge(id),
            Change::Ref(r) => self.upsert_ref(r),
            Change::RefDeleted { id, .. } => self.remove_ref(id),
        }
    }
}
