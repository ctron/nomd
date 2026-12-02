use nomd_common::api::Node;

pub fn center(n: &Node) -> (f64, f64) {
    (n.x + n.w / 2.0, n.y + n.h / 2.0)
}

/// Point on the border of `n`'s box on the line towards `target`.
pub fn border_towards(n: &Node, target: (f64, f64)) -> (f64, f64) {
    let (cx, cy) = center(n);
    let (dx, dy) = (target.0 - cx, target.1 - cy);
    if dx == 0.0 && dy == 0.0 {
        return (cx, cy);
    }
    let tx = if dx != 0.0 { (n.w / 2.0) / dx.abs() } else { f64::INFINITY };
    let ty = if dy != 0.0 { (n.h / 2.0) / dy.abs() } else { f64::INFINITY };
    let t = tx.min(ty);
    (cx + dx * t, cy + dy * t)
}

/// Line between the borders of two nodes.
pub fn edge_line(a: &Node, b: &Node) -> ((f64, f64), (f64, f64)) {
    (border_towards(a, center(b)), border_towards(b, center(a)))
}
