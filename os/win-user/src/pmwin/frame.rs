use super::RectL;

pub const WC_FRAME: u32 = 0xffff_0001;
pub const FS_NOBYTEALIGN: u32 = 0x0010;
pub const FS_DLGBORDER: u32 = 0x0080;
pub const FS_BORDER: u32 = 0x0100;

/// Insets measured from the frame edges to the client edges.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameInsets {
    pub left: i32,
    pub bottom: i32,
    pub right: i32,
    pub top: i32,
}

impl FrameInsets {
    /// Convert between the outer and client rectangles. Alignment moves both
    /// horizontal edges together so it preserves the calculated width.
    pub fn convert(self, rect: &mut RectL, client: bool, horizontal_alignment: i32) -> bool {
        let direction = if client { 1 } else { -1 };
        let mut left = i64::from(rect.left) + direction * i64::from(self.left);
        let mut right = i64::from(rect.right) - direction * i64::from(self.right);
        let bottom = i64::from(rect.bottom) + direction * i64::from(self.bottom);
        let top = i64::from(rect.top) - direction * i64::from(self.top);
        let step = i64::from(horizontal_alignment.max(1));
        let client_left = if client { left } else { i64::from(rect.left) };
        let shift = (client_left + step / 2).div_euclid(step) * step - client_left;
        left += shift;
        right += shift;
        let (Ok(left), Ok(bottom), Ok(right), Ok(top)) =
            (i32::try_from(left), i32::try_from(bottom), i32::try_from(right), i32::try_from(top.max(bottom)))
        else {
            return false;
        };
        *rect = RectL::new(left, bottom, right, top);
        right > left && top > bottom
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_os2_frame_rectangles_in_both_directions() {
        let input = RectL::new(10, 20, 90, 120);
        for (insets, alignment, client, outer) in [
            (FrameInsets { left: 4, bottom: 4, right: 4, top: 19 }, 8,
                RectL::new(16, 24, 88, 101), RectL::new(4, 16, 92, 139)),
            (FrameInsets { left: 4, bottom: 4, right: 4, top: 19 }, 1,
                RectL::new(14, 24, 86, 101), RectL::new(6, 16, 94, 139)),
            (FrameInsets { left: 5, bottom: 5, right: 5, top: 20 }, 8,
                RectL::new(16, 25, 86, 100), RectL::new(3, 15, 93, 140)),
            (FrameInsets { left: 9, bottom: 9, right: 9, top: 24 }, 8,
                RectL::new(16, 29, 78, 96), RectL::new(-1, 11, 97, 144)),
        ] {
            let mut rect = input;
            assert!(insets.convert(&mut rect, true, alignment));
            assert_eq!(rect, client);
            rect = input;
            assert!(insets.convert(&mut rect, false, alignment));
            assert_eq!(rect, outer);
        }
    }
}
