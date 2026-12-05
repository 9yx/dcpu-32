//! Native DCPU-32 PMWIN entry points using the OS/2 4.99 export ordinals.
#![no_std]

use dcpu32_win_user::pmwin::{Message, PostStamp, QueueApi, Thread};
use dcpu32_win_user::Point;

#[path = "pmwin/rects.rs"]
mod rects;

unsafe extern "C" {
    static DCPU32_PMWIN_QUEUE: QueueApi;
}

#[link_section = ".text.os2.246"]
#[no_mangle]
pub extern "C" fn WININITIALIZE(thread: &mut Thread<'_>, options: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.initialize)(thread, options) }
}

#[link_section = ".text.os2.247"]
#[no_mangle]
pub extern "C" fn WINTERMINATE(thread: &mut Thread<'_>, anchor: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.terminate)(thread, anchor) }
}

#[link_section = ".text.os2.58"]
#[no_mangle]
pub extern "C" fn WINCREATEMSGQUEUE(thread: &mut Thread<'_>, anchor: u32, count: i32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.create)(thread, anchor, count) }
}

#[link_section = ".text.os2.59"]
#[no_mangle]
pub extern "C" fn WINDESTROYMSGQUEUE(thread: &mut Thread<'_>, queue: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.destroy)(thread, queue) }
}

#[link_section = ".text.os2.70"]
#[no_mangle]
pub extern "C" fn WINPOSTQUEUEMSG(
    thread: &mut Thread<'_>, queue: u32, id: u16, param1: u32, param2: u32, stamp: &PostStamp,
) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.post)(thread, queue, id, param1, param2, stamp) }
}

#[link_section = ".text.os2.69"]
#[no_mangle]
pub extern "C" fn WINPOSTMSG(
    thread: &mut Thread<'_>, window: u32, id: u16, param1: u32, param2: u32,
) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.post_window)(thread, window, id, param1, param2) }
}

#[link_section = ".text.os2.66"]
#[no_mangle]
pub extern "C" fn WINPEEKMSG(
    thread: &mut Thread<'_>, anchor: u32, output: Option<&mut Message>,
    window: u32, first: u16, last: u16, flags: u32,
) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.peek)(thread, anchor, output, window, first, last, flags) }
}

#[link_section = ".text.os2.71"]
#[no_mangle]
pub extern "C" fn WINQUERYMSGPOS(thread: &Thread<'_>, anchor: u32, output: Option<&mut Point>) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_pos)(thread, anchor, output) }
}

#[link_section = ".text.os2.72"]
#[no_mangle]
pub extern "C" fn WINQUERYMSGTIME(thread: &Thread<'_>, anchor: u32) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.query_time)(thread, anchor) }
}

#[link_section = ".text.os2.65"]
#[no_mangle]
pub extern "C" fn WINGETMSG(
    thread: &mut Thread<'_>, anchor: u32, output: Option<&mut Message>,
    window: u32, first: u16, last: u16,
) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.get)(thread, anchor, output, window, first, last) }
}

#[link_section = ".text.os2.67"]
#[no_mangle]
pub extern "C" fn WINWAITMSG(thread: &mut Thread<'_>, anchor: u32, first: u16, last: u16) -> u32 {
    unsafe { (DCPU32_PMWIN_QUEUE.wait)(thread, anchor, first, last) }
}
