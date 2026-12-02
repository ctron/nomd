//! Desk logic shared by server and frontend.

use crate::api::{Edge, EdgeKind, Node, NodeStatus};
use std::collections::{HashMap, HashSet};

/// Would adding `from depends_on to` create a dependency cycle?
pub fn creates_cycle(edges: &[Edge], from: i64, to: i64) -> bool {
    if from == to {
        return true;
    }
    let mut next: HashMap<i64, Vec<i64>> = HashMap::new();
    for e in edges.iter().filter(|e| e.kind == EdgeKind::DependsOn) {
        next.entry(e.from).or_default().push(e.to);
    }
    // is `from` reachable from `to`?
    let mut seen = HashSet::new();
    let mut stack = vec![to];
    while let Some(n) = stack.pop() {
        if n == from {
            return true;
        }
        if seen.insert(n) {
            stack.extend(next.get(&n).into_iter().flatten());
        }
    }
    false
}

/// Nodes that wait on at least one unfinished dependency.
pub fn blocked_by_dependencies<'a>(
    nodes: impl IntoIterator<Item = &'a Node>,
    edges: impl IntoIterator<Item = &'a Edge>,
) -> HashSet<i64> {
    let open: HashSet<i64> = nodes
        .into_iter()
        .filter(|n| n.status != NodeStatus::Done)
        .map(|n| n.id)
        .collect();
    edges
        .into_iter()
        .filter(|e| e.kind == EdgeKind::DependsOn && open.contains(&e.to) && open.contains(&e.from))
        .map(|e| e.from)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::NodeKind;

    fn dep(id: i64, from: i64, to: i64) -> Edge {
        Edge { id, desk_id: 1, from, to, kind: EdgeKind::DependsOn }
    }

    fn node(id: i64, status: NodeStatus) -> Node {
        Node {
            id,
            desk_id: 1,
            kind: NodeKind::Task,
            title: String::new(),
            body: String::new(),
            status,
            color: None,
            x: 0.0,
            y: 0.0,
            w: 1.0,
            h: 1.0,
            session_id: None,
            version: 1,
        }
    }

    #[test]
    fn cycles() {
        let edges = vec![dep(1, 1, 2), dep(2, 2, 3)];
        assert!(creates_cycle(&edges, 3, 1));
        assert!(creates_cycle(&edges, 2, 1));
        assert!(creates_cycle(&edges, 1, 1));
        assert!(!creates_cycle(&edges, 1, 3));
        assert!(!creates_cycle(&edges, 4, 1));
        let mut rel = edges.clone();
        rel[0].kind = EdgeKind::RelatesTo;
        // relates_to edges do not count as dependencies
        assert!(!creates_cycle(&rel, 3, 1));
        assert!(!creates_cycle(&rel, 2, 1));
        assert!(creates_cycle(&rel, 3, 2));
    }

    #[test]
    fn blocked() {
        let nodes = [node(1, NodeStatus::Todo), node(2, NodeStatus::Done), node(3, NodeStatus::Doing)];
        let edges = [dep(1, 1, 2), dep(2, 3, 1)];
        let b = blocked_by_dependencies(&nodes, &edges);
        assert_eq!(b, HashSet::from([3]));
    }
}
