use dcpu32_win_user::pmwin::{
    ClassInfo, FrameInsets, RectL, Thread, FS_BORDER, FS_DLGBORDER, FS_NOBYTEALIGN, HWND_DESKTOP,
    WM_CALCFRAMERECT, WM_CREATE,
};

use super::{query_sys_value, query_window_ulong};

pub(super) const CLASS_NAME: &[u8] = b"#1";
pub(super) const CLASS: ClassInfo = ClassInfo {
    style: 0x1200_0038,
    proc: Some(procedure),
    window_data: 74,
};

extern "C" fn procedure(thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize) -> usize {
    match message {
        // FRAMECDATA needs the control factory used by WinCreateStdWindow.
        WM_CREATE => usize::from(first != 0),
        WM_CALCFRAMERECT if first != 0 => {
            let style = query_window_ulong(thread, hwnd, -2);
            let metric = |index| query_sys_value(HWND_DESKTOP, index);
            let border = match style & (FS_BORDER | FS_DLGBORDER) {
                bits if bits & FS_DLGBORDER != 0 => [metric(28), metric(29)],
                FS_BORDER => [metric(26), metric(27)],
                _ => [0, 0],
            };
            let x = metric(4).saturating_add(border[0]);
            let y = metric(5).saturating_add(border[1]);
            let insets = FrameInsets { left: x, bottom: y, right: x, top: y.saturating_add(metric(30)) };
            let alignment = if style & FS_NOBYTEALIGN == 0 { metric(49) } else { 1 };
            let rect = unsafe { &mut *(first as *mut RectL) };
            usize::from(insets.convert(rect, second != 0, alignment))
        }
        _ => 0,
    }
}
