//! `rstar` R-tree spatial index for viewport culling, hit testing, and marquee selection.

use rstar::{RTree, RTreeObject, AABB};

use crate::geometry::{element_aabb, hit_element};
use crate::model::{CanvasScene, Point};

/// Indexed reference to an element in `CanvasScene::elements`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ElementNode {
    pub element_index: usize,
    pub id: u64,
    envelope: AABB<[f64; 2]>,
}

impl RTreeObject for ElementNode {
    type Envelope = AABB<[f64; 2]>;

    fn envelope(&self) -> Self::Envelope {
        self.envelope
    }
}

/// R-tree over canvas elements, rebuilt whenever the scene revision changes.
#[derive(Debug, Clone)]
pub struct ElementIndex {
    revision: u64,
    rtree: RTree<ElementNode>,
}

impl ElementIndex {
    pub fn new(scene: &CanvasScene, revision: u64) -> Self {
        let mut index = Self {
            revision: u64::MAX,
            rtree: RTree::new(),
        };
        index.rebuild(scene, revision);
        index
    }

    /// Rebuild the tree from the scene using `RTree::bulk_load`.
    pub fn rebuild(&mut self, scene: &CanvasScene, revision: u64) {
        let nodes: Vec<ElementNode> = scene
            .elements
            .iter()
            .enumerate()
            .filter_map(|(element_index, element)| {
                let (lower, upper) = element_aabb(element);
                if !lower[0].is_finite()
                    || !lower[1].is_finite()
                    || !upper[0].is_finite()
                    || !upper[1].is_finite()
                {
                    return None;
                }
                Some(ElementNode {
                    element_index,
                    id: element.id,
                    envelope: aabb(lower, upper),
                })
            })
            .collect();
        self.rtree = RTree::bulk_load(nodes);
        self.revision = revision;
    }

    /// Rebuild only if `revision` differs from the indexed revision.
    pub fn ensure(&mut self, scene: &CanvasScene, revision: u64) {
        if self.revision != revision {
            self.rebuild(scene, revision);
        }
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn len(&self) -> usize {
        self.rtree.size()
    }

    pub fn is_empty(&self) -> bool {
        self.rtree.size() == 0
    }

    /// Indices of elements whose AABB intersects `world_viewport`, in z-order.
    pub fn visible(&self, scene: &CanvasScene, world_viewport: (Point, Point)) -> Vec<usize> {
        let query = aabb(world_viewport.0, world_viewport.1);
        let mut indices: Vec<usize> = self
            .rtree
            .locate_in_envelope_intersecting(&query)
            .map(|node| node.element_index)
            .filter(|&i| i < scene.elements.len())
            .collect();
        indices.sort_unstable();
        indices
    }

    /// Topmost element under `world_point` passing exact geometry hit testing.
    pub fn hit(&self, scene: &CanvasScene, world_point: Point, tolerance: f64) -> Option<usize> {
        let tol = tolerance.max(0.5);
        let query = aabb(
            [world_point[0] - tol, world_point[1] - tol],
            [world_point[0] + tol, world_point[1] + tol],
        );
        self.rtree
            .locate_in_envelope_intersecting(&query)
            .filter(|node| {
                scene
                    .elements
                    .get(node.element_index)
                    .is_some_and(|e| hit_element(e, world_point, tol))
            })
            .map(|node| node.element_index)
            .max()
    }

    /// Indices of elements whose AABB intersects `world_rect`, in z-order.
    pub fn in_rect(&self, scene: &CanvasScene, world_rect: (Point, Point)) -> Vec<usize> {
        let query = aabb(world_rect.0, world_rect.1);
        let mut indices: Vec<usize> = self
            .rtree
            .locate_in_envelope_intersecting(&query)
            .map(|node| node.element_index)
            .filter(|&i| i < scene.elements.len())
            .collect();
        indices.sort_unstable();
        indices
    }

    /// Resolve an element id to its index in the scene.
    pub fn index_of(&self, scene: &CanvasScene, id: u64) -> Option<usize> {
        scene.elements.iter().position(|e| e.id == id)
    }
}

fn aabb(lower: Point, upper: Point) -> AABB<[f64; 2]> {
    AABB::from_corners(
        [lower[0].min(upper[0]), lower[1].min(upper[1])],
        [lower[0].max(upper[0]), lower[1].max(upper[1])],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{CanvasElement, ElementKind, ElementStyle};

    fn make_scene(count: usize) -> CanvasScene {
        let mut scene = CanvasScene::new();
        for i in 0..count {
            let x = (i % 40) as f64 * 1000.0;
            let y = (i / 40) as f64 * 1000.0;
            scene.push(CanvasElement::new(
                i as u64 + 1,
                ElementKind::Rect {
                    x,
                    y,
                    w: 50.0,
                    h: 50.0,
                },
                ElementStyle::default(),
            ));
        }
        scene
    }

    #[test]
    fn culls_to_viewport() {
        let scene = make_scene(1200);
        let index = ElementIndex::new(&scene, 1);
        assert_eq!(index.len(), 1200);
        let visible = index.visible(&scene, ([950.0, -50.0], [1100.0, 100.0]));
        assert_eq!(visible.len(), 1);
        assert_eq!(scene.elements[visible[0]].id, 2);
        assert!(index
            .visible(&scene, ([-10000.0, -10000.0], [-9000.0, -9000.0]))
            .is_empty());
    }

    #[test]
    fn hit_picks_topmost() {
        let mut scene = CanvasScene::new();
        scene.push(CanvasElement::new(
            1,
            ElementKind::Rect {
                x: 0.0,
                y: 0.0,
                w: 20.0,
                h: 20.0,
            },
            ElementStyle {
                fill: Some(0xffa5d8ff),
                ..ElementStyle::default()
            },
        ));
        scene.push(CanvasElement::new(
            2,
            ElementKind::Line {
                start: [0.0, 10.0],
                end: [20.0, 10.0],
            },
            ElementStyle::default(),
        ));
        let index = ElementIndex::new(&scene, 2);
        assert_eq!(index.hit(&scene, [10.0, 10.0], 2.0), Some(1));
        assert_eq!(index.hit(&scene, [5.0, 10.0], 1.0), Some(1));
        assert_eq!(index.hit(&scene, [50.0, 50.0], 2.0), None);
    }

    #[test]
    fn marquee_query() {
        let scene = make_scene(200);
        let index = ElementIndex::new(&scene, 1);
        let hits = index.in_rect(&scene, ([950.0, -10.0], [2110.0, 60.0]));
        assert_eq!(hits.len(), 2);
    }

    #[test]
    fn index_rebuilds_on_revision_change() {
        let mut scene = make_scene(10);
        let mut index = ElementIndex::new(&scene, 1);
        assert_eq!(index.len(), 10);
        scene.push(CanvasElement::new(
            99,
            ElementKind::Rect {
                x: 5000.0,
                y: 5000.0,
                w: 10.0,
                h: 10.0,
            },
            ElementStyle::default(),
        ));
        index.ensure(&scene, 1);
        assert_eq!(index.len(), 10);
        index.ensure(&scene, 2);
        assert_eq!(index.len(), 11);
        assert_eq!(index.revision(), 2);
    }
}
