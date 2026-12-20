//! Hit-region registration and query.

use rr_core::{RectI, WidgetId};

/// Interactive region registered during the draw phase.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HitRegion {
    pub id: WidgetId,
    pub rect: RectI,
    pub layer: u32,
}

/// Hit-region table for one frame.
#[derive(Debug, Default, Clone)]
pub struct HitMap {
    regions: Vec<HitRegion>,
}

impl HitMap {
    pub fn clear(&mut self) {
        self.regions.clear();
    }

    pub fn push(&mut self, region: HitRegion) {
        self.regions.push(region);
    }

    pub fn regions(&self) -> &[HitRegion] {
        &self.regions
    }

    /// Return the topmost hit widget (largest `layer`, then most recently registered).
    pub fn hit_test(&self, x: i32, y: i32) -> Option<WidgetId> {
        self.regions
            .iter()
            .enumerate()
            .filter(|(_, region)| {
                x >= region.rect.x
                    && x < region.rect.right()
                    && y >= region.rect.y
                    && y < region.rect.bottom()
            })
            .max_by_key(|(index, region)| (region.layer, *index))
            .map(|(_, region)| region.id)
    }
}

#[cfg(test)]
mod tests {
    use super::{HitMap, HitRegion};
    use rr_core::{RectI, WidgetId};

    #[test]
    fn topmost_region_wins() {
        let mut map = HitMap::default();
        map.push(HitRegion {
            id: WidgetId::new(1),
            rect: RectI::new(0, 0, 10, 10),
            layer: 0,
        });
        map.push(HitRegion {
            id: WidgetId::new(2),
            rect: RectI::new(0, 0, 10, 10),
            layer: 1,
        });
        assert_eq!(map.hit_test(5, 5), Some(WidgetId::new(2)));
        assert_eq!(map.hit_test(20, 5), None);
    }
}
