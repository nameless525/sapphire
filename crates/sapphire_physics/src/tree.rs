//! A tree of boxes for what never goes to Jolt: the views of the statics ([`crate::inspect`]) and the f64 mesh probe
//! ([`crate::mesh_axis`]).
//!
//! It says which leaves' own boxes meet a box, exactly, and nothing else. Each node halves its leaves along the longest
//! side of their centers, ties by leaf, so the tree is as shallow as one can be and depends on the boxes alone.

use crate::bounds::Aabb;

/// Its nodes in the order a walk down it meets them.
#[derive(Clone, Debug, Default)]
pub(crate) struct Tree {
    nodes: Vec<Node>,
    depth: u32,
}

#[derive(Clone, Copy, Debug)]
struct Node {
    aabb: Aabb,
    /// The node a walk goes on to when it leaves this one out.
    past: u32,
    /// [`BRANCH`] for a node with others under it.
    leaf: u32,
}

const BRANCH: u32 = u32::MAX;

impl Tree {
    /// A leaf for each box, by its place here.
    pub(crate) fn new(boxes: &[Aabb]) -> Self {
        let mut tree = Self { nodes: Vec::with_capacity(boxes.len() * 2), depth: 0 };
        let mut leaves: Vec<u32> = (0..boxes.len() as u32).collect();
        if !leaves.is_empty() {
            tree.add(boxes, &mut leaves, 1);
        }
        tree
    }

    fn add(&mut self, boxes: &[Aabb], leaves: &mut [u32], depth: u32) {
        self.depth = self.depth.max(depth);
        let of = |leaf: u32| boxes[leaf as usize];
        let at = self.nodes.len();
        let aabb = leaves[1..].iter().fold(of(leaves[0]), |held, &leaf| held.merged(&of(leaf)));
        self.nodes.push(Node { aabb, past: 0, leaf: if leaves.len() == 1 { leaves[0] } else { BRANCH } });
        if leaves.len() > 1 {
            let centers = Aabb::of(leaves.iter().map(|&leaf| of(leaf).center()));
            let axis = (centers.maxs - centers.mins).max_position();
            let half = leaves.len() / 2;
            leaves.select_nth_unstable_by(half, |&a, &b| {
                of(a).center()[axis].total_cmp(&of(b).center()[axis]).then(a.cmp(&b))
            });
            let (low, high) = leaves.split_at_mut(half);
            self.add(boxes, low, depth + 1);
            self.add(boxes, high, depth + 1);
        }
        self.nodes[at].past = self.nodes.len() as u32;
    }

    /// Its levels, the leaves' included: 0 when it's empty.
    pub(crate) fn depth(&self) -> u32 {
        self.depth
    }

    /// The leaves whose boxes meet `area`, in the tree's order.
    pub(crate) fn meeting(&self, area: Aabb) -> impl Iterator<Item = u32> + '_ {
        let mut at = 0;
        std::iter::from_fn(move || {
            while let Some(node) = self.nodes.get(at) {
                let meets = node.aabb.intersects(&area);
                at = if meets { at + 1 } else { node.past as usize };
                if meets && node.leaf != BRANCH {
                    return Some(node.leaf);
                }
            }
            None
        })
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec3;

    use super::*;

    #[test]
    fn it_finds_what_a_scan_finds_and_stays_shallow() {
        let mut state = 0x2545_f491_u32;
        let mut unit = move || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            (state >> 8) as f32 / (1u32 << 24) as f32
        };
        for count in [0, 1, 2, 3, 7, 64, 1000] {
            let mut point = || Vec3::new(unit(), unit(), unit());
            // Every fourth in one place, which no axis tells apart.
            let boxes: Vec<Aabb> = (0..count)
                .map(|at| {
                    let center = if at % 4 == 0 { Vec3::ONE } else { point() * 20.0 };
                    Aabb::around(center, point())
                })
                .collect();
            let tree = Tree::new(&boxes);
            assert_eq!(
                tree.depth(),
                if count == 0 { 0 } else { (count as u32).next_power_of_two().ilog2() + 1 }
            );
            for _ in 0..200 {
                let area = Aabb::around(point() * 20.0, point() * 4.0);
                let mut found: Vec<u32> = tree.meeting(area).collect();
                found.sort_unstable();
                let scanned = (0..count as u32).filter(|&at| boxes[at as usize].intersects(&area));
                assert!(found.into_iter().eq(scanned), "{count} boxes");
            }
        }
    }
}
