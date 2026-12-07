use dcpu32_user::ninep::pm_queue::PmResizeCopy;
use dcpu32_win_user::pmwin::{RectL, WVR_ALIGNBOTTOM, WVR_ALIGNLEFT, WVR_ALIGNRIGHT, WVR_ALIGNTOP, WVR_REDRAW};

/// Resolve the callback's source and destination rectangles to local pixel coordinates.
pub(super) fn valid_pixels(before: RectL, after: RectL, returned: [RectL; 2], flags: u32) -> Option<PmResizeCopy> {
    const HORIZONTAL: u32 = WVR_ALIGNLEFT | WVR_ALIGNRIGHT;
    const VERTICAL: u32 = WVR_ALIGNBOTTOM | WVR_ALIGNTOP;
    if flags & !(HORIZONTAL | VERTICAL | WVR_REDRAW) != 0 || flags & WVR_REDRAW != 0
        || flags & HORIZONTAL == HORIZONTAL || flags & VERTICAL == VERTICAL
    {
        return None;
    }
    let extent = |rectangle: RectL| {
        [rectangle.right.saturating_sub(rectangle.left), rectangle.top.saturating_sub(rectangle.bottom)]
    };
    let (source, target, size) = if flags == 0 {
        let [source, target] = returned;
        let [width, height] = extent(source);
        let [other_width, other_height] = extent(target);
        (
            [source.left.saturating_sub(before.left), source.bottom.saturating_sub(before.bottom)],
            [target.left.saturating_sub(after.left), target.bottom.saturating_sub(after.bottom)],
            [width.min(other_width), height.min(other_height)],
        )
    } else {
        let [width, height] = extent(before);
        let [other_width, other_height] = extent(after);
        let size = [width.min(other_width), height.min(other_height)];
        let offset = |[w, h]: [i32; 2]| [
            if flags & WVR_ALIGNRIGHT != 0 { w.saturating_sub(size[0]) } else { 0 },
            if flags & WVR_ALIGNTOP != 0 { h.saturating_sub(size[1]) } else { 0 },
        ];
        (offset([width, height]), offset([other_width, other_height]), size)
    };
    if size[0] <= 0 || size[1] <= 0 { return None; }
    Some(PmResizeCopy { source, target, size })
}
