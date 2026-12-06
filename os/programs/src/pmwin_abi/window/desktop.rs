use super::alloc::boxed::Box;
use dcpu32_gpi::device::CachedWindowPs;
use dcpu32_user::ninep::pm_queue::WM_MOUSEMOVE;
use dcpu32_win_user::pmwin::{Paint, RectL, Thread, HWND_DESKTOP, SPTR_ARROW, WM_PAINT};

pub(in crate::pmwin_abi) extern "C" fn procedure(
    thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize,
) -> usize {
    if super::session_window(hwnd) != HWND_DESKTOP { return 0; }
    match message {
        WM_PAINT => paint_background(thread),
        id if id == u32::from(WM_MOUSEMOVE) => super::pointer::set_for_window(thread, hwnd, SPTR_ARROW),
        0x71 | 0x74 | 0x77 => {}
        _ => return super::def_window_proc(thread, hwnd, message, first, second),
    }
    0
}

fn paint_background(thread: &Thread<'_>) {
    const SYSCLR_BACKGROUND: i32 = -24;
    let mut slot = Box::write(Box::new_uninit(), CachedWindowPs::default());
    let mut paint = Paint::cached(&mut slot);
    let mut damage = RectL::EMPTY;
    if super::begin_paint(thread, HWND_DESKTOP, &mut paint, Some(&mut damage)) == 1 {
        let _ = paint.presentation_space().fill_device_rectangle(super::super::device_rect(damage), SYSCLR_BACKGROUND);
        super::end_paint(thread, &mut paint);
    }
}
