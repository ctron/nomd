//! Desk logic shared by server and frontend.

use crate::api::{Edge, EdgeKind};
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

#[cfg(test)]
mod tests {
    use super::*;

    fn dep(id: i64, from: i64, to: i64) -> Edge {
        Edge { id, desk_id: 1, from, to, kind: EdgeKind::DependsOn }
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
}
