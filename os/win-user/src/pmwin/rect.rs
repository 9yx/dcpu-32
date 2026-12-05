use crate::Point;

/// Presentation Manager coordinates grow upward and use half-open edges.
/// PM 4.99 geometry interprets each coordinate as a signed word in a LONG slot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct RectL {
    pub left: i32,
    pub bottom: i32,
    pub right: i32,
    pub top: i32,
}

impl RectL {
    pub const EMPTY: Self = Self::new(0, 0, 0, 0);

    #[inline(always)]
    pub const fn new(left: i32, bottom: i32, right: i32, top: i32) -> Self {
        Self { left, bottom, right, top }
    }

    #[inline(always)]
    pub const fn word_coordinates(self) -> Self {
        Self::new(self.left as i16 as i32, self.bottom as i16 as i32,
            self.right as i16 as i32, self.top as i16 as i32)
    }

    #[inline(always)]
    pub const fn is_empty(self) -> bool {
        let rect = self.word_coordinates();
        rect.left >= rect.right || rect.bottom >= rect.top
    }

    #[inline(always)]
    pub const fn contains(self, point: Point) -> bool {
        let rect = self.word_coordinates();
        let x = point.x as i16 as i32;
        let y = point.y as i16 as i32;
        rect.left <= x && x < rect.right && rect.bottom <= y && y < rect.top
    }

    #[inline(always)]
    pub fn equal(self, other: Self) -> bool {
        let rect = self.word_coordinates();
        let other = other.word_coordinates();
        (rect.is_empty() && other.is_empty())
            || (rect.left == other.left && rect.bottom == other.bottom
                && rect.right == other.right && rect.top == other.top)
    }

    #[inline(always)]
    pub fn offset(self, x: i32, y: i32) -> Self {
        let add = |value: i32, delta: i32| i32::from((value as i16).wrapping_add(delta as i16));
        Self::new(add(self.left, x), add(self.bottom, y), add(self.right, x), add(self.top, y))
    }

    #[inline(always)]
    pub fn inflate(self, x: i32, y: i32) -> Self {
        let expanded = self.offset(x, y);
        let contracted = self.offset(x.wrapping_neg(), y.wrapping_neg());
        Self::new(contracted.left, contracted.bottom, expanded.right, expanded.top)
    }

    #[inline(always)]
    pub fn intersection(self, other: Self) -> Self {
        let rect = self.word_coordinates();
        let other = other.word_coordinates();
        let overlap = Self::new(
            rect.left.max(other.left), rect.bottom.max(other.bottom),
            rect.right.min(other.right), rect.top.min(other.top),
        );
        if overlap.is_empty() { Self::EMPTY } else { overlap }
    }

    #[inline(always)]
    pub fn union(self, other: Self) -> Self {
        let rect = self.word_coordinates();
        let other = other.word_coordinates();
        if rect.is_empty() {
            return other;
        }
        if other.is_empty() {
            return rect;
        }
        Self::new(rect.left.min(other.left), rect.bottom.min(other.bottom),
            rect.right.max(other.right), rect.top.max(other.top))
    }

    #[inline(always)]
    pub fn subtract(self, other: Self) -> Self {
        let mut rect = self.word_coordinates();
        let overlap = rect.intersection(other);
        if overlap.is_empty() {
            return rect;
        }
        if overlap.bottom == rect.bottom && overlap.top == rect.top {
            if overlap.left == rect.left && overlap.right == rect.right {
                return Self::EMPTY;
            }
            if overlap.left == rect.left {
                rect.left = overlap.right;
            } else if overlap.right == rect.right {
                rect.right = overlap.left;
            }
        } else if overlap.left == rect.left && overlap.right == rect.right {
            if overlap.bottom == rect.bottom {
                rect.bottom = overlap.top;
            } else if overlap.top == rect.top {
                rect.top = overlap.bottom;
            }
        }
        rect
    }
}
