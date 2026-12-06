use dcpu32_gdi::{Point, Rect, Region};

/// Scroll geometry in client coordinates, with PM's increasing vertical axis.
pub(crate) struct ScrollPlan {
    source: Rect,
    viewport: Rect,
    pub delta: Point,
}

impl ScrollPlan {
    pub fn new(client: Rect, source: Option<Rect>, clip: Option<Rect>, delta: Point) -> Self {
        let source = source.unwrap_or(client).intersection(client);
        Self { source, viewport: clip.unwrap_or(source).intersection(client), delta }
    }

    fn translated(&self, rect: Rect) -> Rect {
        if rect.is_empty() { return Rect::default(); }
        Rect::new(
            rect.left.saturating_add(self.delta.x), rect.top.saturating_add(self.delta.y),
            rect.right.saturating_add(self.delta.x), rect.bottom.saturating_add(self.delta.y),
        )
    }

    /// Remove the pixels for which the retained source can supply a valid copy.
    #[inline(never)]
    pub fn regions(
        &self, backing: Rect, dirty: &[[i32; 4]], copied: &mut Region, exposed: &mut Region,
    ) -> Result<(), u32> {
        if self.delta == Point::default() {
            copied.set_rectangle(Rect::default());
            exposed.set_rectangle(Rect::default());
            return Ok(());
        }
        let source = self.source.intersection(self.viewport);
        let destination = self.translated(self.source).intersection(self.viewport);
        copied.set_rectangle(destination);
        copied.exclude_rect(source).map_err(|_| crate::ENOSPC)?;
        exposed.set_rectangle(source);
        exposed.extend_disjoint(copied).map_err(|_| crate::ENOSPC)?;
        copied.set_rectangle(
            self.translated(source.intersection(backing)).intersection(self.viewport).intersection(backing),
        );
        for &[left, bottom, right, top] in dirty {
            copied.exclude_rect(self.translated(Rect::new(left, bottom, right, top))).map_err(|_| crate::ENOSPC)?;
        }
        for &rect in copied.rectangles() {
            exposed.exclude_rect(rect).map_err(|_| crate::ENOSPC)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_clip_can_include_the_translated_edge_and_clips_both_reads_and_writes() {
        let client = Rect::new(0, 0, 100, 100);
        let source = Rect::new(10, 20, 60, 80);
        let clip = Rect::new(25, 25, 75, 60);
        let mut copied = Region::EMPTY;
        let mut exposed = Region::EMPTY;
        let plan = ScrollPlan::new(client, Some(source), Some(clip), Point::new(5, 0));
        plan.regions(client, &[], &mut copied, &mut exposed).unwrap();
        assert_eq!(copied.rectangles(), &[Rect::new(30, 25, 65, 60)]);
        assert_eq!(exposed.rectangles(), &[Rect::new(25, 25, 30, 60)]);
        let plan = ScrollPlan::new(client, Some(source), None, Point::new(5, 0));
        plan.regions(client, &[], &mut copied, &mut exposed).unwrap();
        assert_eq!(copied.rectangles(), &[Rect::new(15, 20, 60, 80)]);
        assert_eq!(exposed.rectangles(), &[Rect::new(10, 20, 15, 80)]);
    }

    #[test]
    fn scroll_exposes_unbacked_pixels_and_translated_pending_damage() {
        let client = Rect::new(0, 0, 100, 80);
        let mut copied = Region::EMPTY;
        let mut exposed = Region::EMPTY;
        let plan = ScrollPlan::new(client, None, None, Point::new(5, 7));
        plan.regions(Rect::new(10, 0, 100, 80), &[[30, 20, 32, 22]], &mut copied, &mut exposed).unwrap();
        assert!(copied.contains(Point::new(15, 7)));
        assert!(!copied.contains(Point::new(14, 7)));
        assert!(exposed.contains(Point::new(35, 27)));
        assert!(!exposed.contains(Point::new(37, 27)));
        let plan = ScrollPlan::new(client, None, None, Point::default());
        plan.regions(Rect::default(), &[], &mut copied, &mut exposed).unwrap();
        assert!(copied.rectangles().is_empty() && exposed.rectangles().is_empty());
    }
}
