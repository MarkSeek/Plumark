//! Shared layered DAG layout used by the flowchart and state diagram renderers.
//!
//! Nodes are ranked with the longest-path method (cycles are broken by ignoring back
//! edges), ordered within each rank by barycenter sweeps, then packed along the cross
//! axis and centered. Edge routing helpers turn node rectangles into orthogonal paths.

/// Main axis direction of a layered layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// Ranks stack top to bottom.
    TopDown,
    /// Ranks stack left to right.
    LeftRight,
}

/// Size of one node as `(width, height)`.
pub type NodeSize = (f32, f32);

/// Compute the rank of every node: 0 for roots, increasing along edges.
pub fn compute_ranks(node_count: usize, edges: &[(usize, usize)]) -> Vec<usize> {
    let mut ranks = vec![0usize; node_count];
    if node_count == 0 {
        return ranks;
    }
    // Iterative DFS with an on-stack marker; edges back into the current path are
    // collected and excluded from ranking so cycles cannot inflate the ranks.
    let mut adjacency: Vec<Vec<usize>> = vec![Vec::new(); node_count];
    for &(from, to) in edges {
        if from != to && !adjacency[from].contains(&to) {
            adjacency[from].push(to);
        }
    }
    let mut color = vec![0u8; node_count]; // 0 = unvisited, 1 = on stack, 2 = done
    let mut postorder: Vec<usize> = Vec::with_capacity(node_count);
    let mut back_edges: std::collections::HashSet<(usize, usize)> =
        std::collections::HashSet::new();
    for start in 0..node_count {
        if color[start] != 0 {
            continue;
        }
        let mut stack: Vec<(usize, usize)> = vec![(start, 0)];
        color[start] = 1;
        while let Some(&mut (node, ref mut cursor)) = stack.last_mut() {
            if *cursor < adjacency[node].len() {
                let next = adjacency[node][*cursor];
                *cursor += 1;
                if color[next] == 0 {
                    color[next] = 1;
                    stack.push((next, 0));
                } else if color[next] == 1 {
                    back_edges.insert((node, next));
                }
            } else {
                color[node] = 2;
                postorder.push(node);
                stack.pop();
            }
        }
    }
    // Relax ranks in reverse postorder (topological order of the acyclic edge set).
    for &node in postorder.iter().rev() {
        for &next in &adjacency[node] {
            if back_edges.contains(&(node, next)) {
                continue;
            }
            ranks[next] = ranks[next].max(ranks[node] + 1);
        }
    }
    pull_up_merge_nodes(node_count, &adjacency, &back_edges, &mut ranks);
    ranks
}

/// Pull merge nodes up so the edge from their deepest predecessor becomes flat.
///
/// Longest-path ranking pushes the merge target of uneven branches below its siblings
/// (`B-->C`, `B-->D`, `D-->C` places `C` a full rank under `D`), which renders the
/// branch pair as a vertical chain. When a node has several predecessors at different
/// ranks, moving it up to the deepest predecessor's rank shortens every incoming edge
/// and reproduces the compact side-by-side branching of the official renderer.
/// Diamonds with same-rank predecessors are left untouched so they keep their shape.
fn pull_up_merge_nodes(
    node_count: usize,
    adjacency: &[Vec<usize>],
    back_edges: &std::collections::HashSet<(usize, usize)>,
    ranks: &mut [usize],
) {
    let mut predecessors: Vec<Vec<usize>> = vec![Vec::new(); node_count];
    let mut successors: Vec<Vec<usize>> = vec![Vec::new(); node_count];
    for (from, links) in adjacency.iter().enumerate() {
        for &to in links {
            if back_edges.contains(&(from, to)) {
                continue;
            }
            predecessors[to].push(from);
            successors[from].push(to);
        }
    }
    let mut changed = true;
    let mut passes = 0;
    while changed && passes <= node_count {
        changed = false;
        passes += 1;
        for node in 0..node_count {
            let preds = &predecessors[node];
            let Some(deepest) = preds.iter().map(|&pred| ranks[pred]).max() else {
                continue;
            };
            let successors_ok =
                |target: usize| successors[node].iter().all(|&succ| ranks[succ] >= target);
            if preds.len() >= 2 {
                let shallowest = preds.iter().map(|&pred| ranks[pred]).min().unwrap_or(0);
                // Only merge points fed by uneven branches move; equal-rank diamonds stay.
                if deepest != shallowest && deepest < ranks[node] && successors_ok(deepest) {
                    ranks[node] = deepest;
                    changed = true;
                    continue;
                }
            }
            // Tighten slack edges: a node more than one rank under its deepest
            // predecessor moves to the rank just below it (never onto it).
            if ranks[node] > deepest + 1 && successors_ok(deepest + 1) {
                ranks[node] = deepest + 1;
                changed = true;
            }
        }
    }
}

/// Order nodes within each rank by four barycenter sweeps to reduce edge crossings.
/// Returns all node indices ordered rank by rank, matching the final slot layout.
pub fn order_by_barycenter(
    node_count: usize,
    edges: &[(usize, usize)],
    ranks: &[usize],
) -> Vec<usize> {
    let rank_count = ranks
        .iter()
        .copied()
        .max()
        .map(|rank| rank + 1)
        .unwrap_or(1);
    let mut slots: Vec<Vec<usize>> = vec![Vec::new(); rank_count];
    for node in 0..node_count {
        slots[ranks[node]].push(node);
    }
    let mut positions = vec![0usize; node_count];
    for rank in 0..rank_count {
        for (index, &node) in slots[rank].iter().enumerate() {
            positions[node] = index;
        }
    }
    let mut predecessors: Vec<Vec<usize>> = vec![Vec::new(); node_count];
    let mut successors: Vec<Vec<usize>> = vec![Vec::new(); node_count];
    for &(from, to) in edges {
        if from != to {
            successors[from].push(to);
            predecessors[to].push(from);
        }
    }
    for pass in 0..4 {
        let forward = pass % 2 == 0;
        let sweep: Vec<usize> = if forward {
            (0..rank_count).collect()
        } else {
            (0..rank_count).rev().collect()
        };
        for rank in sweep {
            let neighbors = if forward { &predecessors } else { &successors };
            slots[rank].sort_by_key(|&node| {
                let list = &neighbors[node];
                if list.is_empty() {
                    (i64::from(node as u32), node)
                } else {
                    let sum: f32 = list.iter().map(|&other| positions[other] as f32).sum();
                    ((sum / list.len() as f32 * 1024.0).round() as i64, node)
                }
            });
            for (index, &node) in slots[rank].iter().enumerate() {
                positions[node] = index;
            }
        }
    }
    slots.into_iter().flatten().collect()
}

/// Assign top-left positions to all nodes. Returns positions plus the total `(width, height)`.
pub fn assign_positions(
    node_count: usize,
    ranks: &[usize],
    order: &[usize],
    sizes: &[NodeSize],
    direction: Direction,
    rank_gap: f32,
    peer_gap: f32,
    margin: f32,
) -> (Vec<(f32, f32)>, f32, f32) {
    let mut positions = vec![(0.0f32, 0.0f32); node_count];
    if node_count == 0 {
        return (positions, margin * 2.0, margin * 2.0);
    }
    let rank_count = ranks.iter().copied().max().unwrap_or(0) + 1;
    // Slot of each node within its rank, following `order`.
    let mut slot = vec![0usize; node_count];
    {
        let mut counters = vec![0usize; rank_count];
        for &node in order {
            slot[node] = counters[ranks[node]];
            counters[ranks[node]] += 1;
        }
    }
    let rank_members = |rank: usize| -> Vec<usize> {
        (0..node_count)
            .filter(|&node| ranks[node] == rank)
            .collect()
    };
    // Main-axis offsets: each rank is offset by the largest node size in preceding ranks.
    let mut rank_offsets = vec![0.0f32; rank_count];
    let mut cursor = margin;
    for rank in 0..rank_count {
        rank_offsets[rank] = cursor;
        let max_extent = rank_members(rank)
            .iter()
            .map(|&node| {
                if direction == Direction::TopDown {
                    sizes[node].1
                } else {
                    sizes[node].0
                }
            })
            .fold(0.0f32, f32::max);
        cursor += max_extent + rank_gap;
    }
    let total_main = (cursor - rank_gap - margin).max(0.0) + margin;
    // Cross-axis: pack each rank and center it, then normalize so the minimum is `margin`.
    let mut min_cross = f32::MAX;
    let mut max_cross = 0.0f32;
    for rank in 0..rank_count {
        let members = rank_members(rank);
        let cross_sizes: Vec<f32> = members
            .iter()
            .map(|&node| {
                if direction == Direction::TopDown {
                    sizes[node].0
                } else {
                    sizes[node].1
                }
            })
            .collect();
        let total_cross: f32 =
            cross_sizes.iter().sum::<f32>() + peer_gap * members.len().saturating_sub(1) as f32;
        let mut cross = -total_cross / 2.0;
        for (index, &node) in members.iter().enumerate() {
            if direction == Direction::TopDown {
                positions[node] = (cross, rank_offsets[rank]);
            } else {
                positions[node] = (rank_offsets[rank], cross);
            }
            cross += cross_sizes[index] + peer_gap;
        }
        min_cross = min_cross.min(-total_cross / 2.0);
        max_cross = max_cross.max(-total_cross / 2.0 + total_cross);
    }
    let shift = margin - min_cross;
    for position in &mut positions {
        if direction == Direction::TopDown {
            position.0 += shift;
        } else {
            position.1 += shift;
        }
    }
    let total_cross = (max_cross - min_cross) + margin * 2.0;
    let (width, height) = if direction == Direction::TopDown {
        (total_cross, total_main)
    } else {
        (total_main, total_cross)
    };
    (positions, width.max(margin * 2.0), height.max(margin * 2.0))
}

/// Route an edge from the bottom center of the source to the top center of the target
/// (or the transposed sides for `LeftRight`), with an orthogonal middle segment.
/// Same-rank (`flat`) edges connect the facing sides of the two nodes directly.
pub fn route_edge(
    from: (f32, f32, f32, f32),
    to: (f32, f32, f32, f32),
    direction: Direction,
    flat: bool,
) -> Vec<(f32, f32)> {
    let (fx, fy, fw, fh) = from;
    let (tx, ty, tw, th) = to;
    if flat {
        if direction == Direction::TopDown {
            let from_center_y = fy + fh / 2.0;
            let to_center_y = ty + th / 2.0;
            if tx >= fx {
                return vec![(fx + fw, from_center_y), (tx, to_center_y)];
            }
            return vec![(fx, from_center_y), (tx + tw, to_center_y)];
        }
        let from_center_x = fx + fw / 2.0;
        let to_center_x = tx + tw / 2.0;
        if ty >= fy {
            return vec![(from_center_x, fy + fh), (to_center_x, ty)];
        }
        return vec![(from_center_x, fy), (to_center_x, ty + th)];
    }
    let (fx, fy, fw, fh) = from;
    let (tx, ty, _tw, th) = to;
    if direction == Direction::TopDown {
        let sx = fx + fw / 2.0;
        let sy = fy + fh;
        let ex = tx + _tw / 2.0;
        let ey = ty;
        if (sx - ex).abs() < 0.5 {
            return vec![(sx, sy), (ex, ey)];
        }
        let mid = if ey > sy {
            (sy + ey) / 2.0
        } else {
            sy.max(ey) + 20.0
        };
        vec![(sx, sy), (sx, mid), (ex, mid), (ex, ey)]
    } else {
        let sx = fx + fw;
        let sy = fy + fh / 2.0;
        let ex = tx;
        let ey = ty + th / 2.0;
        if (sy - ey).abs() < 0.5 {
            return vec![(sx, sy), (ex, ey)];
        }
        let mid = if ex > sx {
            (sx + ex) / 2.0
        } else {
            sx.max(ex) + 20.0
        };
        vec![(sx, sy), (mid, sy), (mid, ey), (ex, ey)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks_follow_longest_path_and_break_cycles() {
        // A -> B -> C and B -> D; plus a cycle C -> A which must be ignored for ranking.
        let ranks = compute_ranks(4, &[(0, 1), (1, 2), (1, 3), (2, 0)]);
        assert_eq!(ranks[0], 0);
        assert_eq!(ranks[1], 1);
        assert_eq!(ranks[2], 2);
        assert_eq!(ranks[3], 2);
    }

    #[test]
    fn positions_are_non_negative_and_inside_total_extent() {
        let ranks = compute_ranks(3, &[(0, 1), (0, 2)]);
        let order = order_by_barycenter(3, &[(0, 1), (0, 2)], &ranks);
        let sizes = [(120.0, 40.0), (80.0, 40.0), (80.0, 40.0)];
        let (positions, width, height) = assign_positions(
            3,
            &ranks,
            &order,
            &sizes,
            Direction::TopDown,
            60.0,
            40.0,
            8.0,
        );
        for (node, &(x, y)) in positions.iter().enumerate() {
            let (w, h) = sizes[node];
            assert!(x >= 0.0 && y >= 0.0, "negative position {x},{y}");
            assert!(x + w <= width + 0.5, "node {node} overflows width");
            assert!(y + h <= height + 0.5, "node {node} overflows height");
        }
        assert!(width >= 120.0 && height >= 3.0 * 40.0);
    }

    #[test]
    fn routing_connects_bottom_center_to_top_center() {
        let path = route_edge(
            (0.0, 0.0, 100.0, 40.0),
            (0.0, 100.0, 100.0, 40.0),
            Direction::TopDown,
            false,
        );
        assert_eq!(path.first(), Some(&(50.0, 40.0)));
        assert_eq!(path.last(), Some(&(50.0, 100.0)));
    }

    #[test]
    fn flat_edges_connect_facing_sides() {
        // Same-rank pair side by side: the connector runs horizontally between them.
        let path = route_edge(
            (0.0, 0.0, 80.0, 40.0),
            (120.0, 0.0, 80.0, 40.0),
            Direction::TopDown,
            true,
        );
        assert_eq!(path, vec![(80.0, 20.0), (120.0, 20.0)]);
        // Reversed order: exits the right side of the right node into the left side of the left node.
        let reversed = route_edge(
            (120.0, 0.0, 80.0, 40.0),
            (0.0, 0.0, 80.0, 40.0),
            Direction::TopDown,
            true,
        );
        assert_eq!(reversed, vec![(120.0, 20.0), (80.0, 20.0)]);
    }

    #[test]
    fn merge_nodes_pull_up_to_the_deepest_predecessor_rank() {
        // The login flowchart: C must share D's rank so the branch pair sits side by side.
        // A=0 B=1; B->C, B->D, D->C, C->E.
        let ranks = compute_ranks(5, &[(0, 1), (1, 2), (1, 3), (3, 2), (2, 4)]);
        assert_eq!(ranks[3], 2, "D stays one rank under B");
        assert_eq!(ranks[2], 2, "C pulls up to D's rank");
        assert_eq!(ranks[4], 3, "E follows C");
    }

    #[test]
    fn diamonds_keep_their_rank_shape() {
        // A->B, A->C, B->D, C->D: equal-rank predecessors must not trigger a pull-up.
        let ranks = compute_ranks(4, &[(0, 1), (0, 2), (1, 3), (2, 3)]);
        assert_eq!(ranks, vec![0, 1, 1, 2]);
    }
}
