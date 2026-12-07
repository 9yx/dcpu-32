use super::{RectL, WindowPos, SWP_HIDE, SWP_MOVE, SWP_NOADJUST, SWP_SHOW, SWP_SIZE};

pub const WC_FRAME: u32 = 0xffff_0001;
pub const WC_TITLEBAR: u32 = 0xffff_0009;
pub const WC_SIZEBORDER: u32 = 0xffff_000a;
pub const TBM_SETHILITE: u32 = 0x01e3;
pub const TBM_QUERYHILITE: u32 = 0x01e4;
pub const WM_TRACKFRAME: u32 = 0x0045;
pub const WM_QUERYTRACKINFO: u32 = 0x004c;
pub const WM_QUERYFRAMEINFO: u32 = 0x0050;
pub const FI_FRAME: u32 = 0x0001;
pub const FI_OWNERHIDE: u32 = 0x0002;
pub const FI_ACTIVATEOK: u32 = 0x0004;
pub const FI_NOMOVEWITHOWNER: u32 = 0x0008;
pub const FS_NOBYTEALIGN: u32 = 0x0010;
pub const FS_NOMOVEWITHOWNER: u32 = 0x0020;
pub const FS_DLGBORDER: u32 = 0x0080;
pub const FS_BORDER: u32 = 0x0100;
pub const FS_SIZEBORDER: u32 = 0x0800;
pub const FID_SIZEBORDER: u16 = 0x8001;
pub const FID_SYSMENU: u16 = 0x8002;
pub const FID_CLIENT: u16 = 0x8008;
pub const STANDARD_FRAME_CONTROL_CAPACITY: usize = (FID_CLIENT - FID_SIZEBORDER + 1) as usize;

/// Native parameters for WinCreateStdWindow.
#[repr(C)]
pub struct CreateStdWindow {
    pub parent: u32,
    pub style: u32,
    pub flags: *const u32,
    pub client_class: *const u8,
    pub title: *const u8,
    pub client_style: u32,
    pub module: u32,
    pub id: u16,
    pub client: *mut u32,
}

/// Native FRAMECDATA for constructing the controls of a frame window.
#[repr(C)]
pub struct FrameCreateData {
    pub size: u16,
    pub flags: u32,
    pub module: u32,
    pub resource_id: u16,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct FrameControls {
    pub system_menu: u32,
    pub title: u32,
    pub min_max: u32,
    pub menu_bar: u32,
    pub vertical_scroll: u32,
    pub horizontal_scroll: u32,
    pub client: u32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct FrameMetrics {
    pub border: [i32; 2],
    pub title_height: i32,
    pub system_menu_width: i32,
    pub min_max_width: i32,
    pub menu_height: i32,
    pub vertical_scroll_width: i32,
    pub horizontal_scroll_height: i32,
}

impl FrameControls {
    /// Return the sizing border (when present), followed by the
    /// standard controls in placement order and the full client rectangle.
    pub fn format(
        self, outer: RectL, size_border: u32, metrics: FrameMetrics,
    ) -> ([WindowPos; STANDARD_FRAME_CONTROL_CAPACITY], RectL) {
        let [x, y] = metrics.border.map(|value| value.max(0));
        let RectL { left, bottom, right, top } = outer;
        let left = left.saturating_add(x);
        let bottom = bottom.saturating_add(y);
        let right = right.saturating_sub(x).max(left);
        let top = top.saturating_sub(y).max(bottom);

        let title_present = self.title != 0 || self.system_menu != 0 || self.min_max != 0;
        let title_height = if title_present { metrics.title_height.clamp(0, top.saturating_sub(bottom)) } else { 0 };
        let caption_bottom = top - title_height;
        let system_width = if self.system_menu != 0 { metrics.system_menu_width.max(0) } else { 0 };
        let min_max_width = if self.min_max != 0 { metrics.min_max_width.max(0) } else { 0 };
        let title_left = left.saturating_add(system_width);
        let title_right = right.saturating_sub(min_max_width);

        let menu_height = if self.menu_bar != 0 {
            metrics.menu_height.clamp(0, caption_bottom.saturating_sub(bottom))
        } else { 0 };
        let client_top = caption_bottom - menu_height;
        let client_height = client_top.saturating_sub(bottom);
        let horizontal_height = if self.horizontal_scroll != 0 && client_height != 0 {
            metrics.horizontal_scroll_height.clamp(0, client_height.saturating_add(1))
        } else { 0 };
        let client_bottom = bottom.saturating_add(horizontal_height.saturating_sub(1).max(0));
        let vertical_width = if self.vertical_scroll != 0 { metrics.vertical_scroll_width.max(0) } else { 0 };
        let client_right = right.saturating_sub(vertical_width.saturating_sub(1).max(0)).max(left);
        let client = RectL::new(left, client_bottom, client_right, client_top);
        let position = |window, rect: RectL| {
            let width = rect.right.saturating_sub(rect.left);
            let height = rect.top.saturating_sub(rect.bottom);
            let flags = if width > 0 && height > 0 { SWP_MOVE | SWP_SIZE | SWP_SHOW } else { SWP_HIDE };
            WindowPos { flags: flags | SWP_NOADJUST, width, height, x: rect.left, y: rect.bottom, window,
                ..WindowPos::default() }
        };
        let horizontal_bottom = if horizontal_height == 0 { bottom } else { bottom.saturating_sub(1) };
        ([
            position(size_border, outer),
            position(self.system_menu, RectL::new(left, caption_bottom, title_left, top)),
            position(self.title, RectL::new(title_left, caption_bottom, title_right, top)),
            position(self.min_max, RectL::new(title_right, caption_bottom, right, top)),
            position(self.menu_bar, RectL::new(left, client_top, right, caption_bottom)),
            position(self.vertical_scroll, RectL::new(client_right, client_bottom.saturating_sub(1),
                client_right.saturating_add(vertical_width), client_top.saturating_add(1))),
            position(self.horizontal_scroll, RectL::new(left.saturating_sub(1), horizontal_bottom,
                client_right.saturating_add(1), horizontal_bottom.saturating_add(horizontal_height))),
            position(self.client, client),
        ], client)
    }
}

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
    fn formats_standard_controls_in_os2_order() {
        let controls = FrameControls { title: 2, vertical_scroll: 3, horizontal_scroll: 4, client: 5,
            ..FrameControls::default() };
        let metrics = FrameMetrics { border: [4, 4], title_height: 15, vertical_scroll_width: 17,
            horizontal_scroll_height: 15, ..FrameMetrics::default() };
        let (positions, client) = controls.format(RectL::new(10, 20, 90, 120), 1, metrics);
        assert_eq!(client, RectL::new(14, 38, 70, 101));
        let records = positions.map(|pos| (pos.window, pos.flags, pos.x, pos.y, pos.width, pos.height));
        assert_eq!(
            [records[0], records[2], records[5], records[6], records[7]],
            [(1, 0x4b, 10, 20, 80, 100), (2, 0x4b, 14, 101, 72, 15), (3, 0x4b, 70, 37, 17, 65),
             (4, 0x4b, 13, 23, 58, 15), (5, 0x4b, 14, 38, 56, 63)],
        );
    }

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
