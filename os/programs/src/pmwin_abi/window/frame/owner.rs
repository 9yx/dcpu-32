use dcpu32_user::allocator::Buffer;
use dcpu32_win_user::pmwin::{
    Thread, WindowPos, FI_ACTIVATEOK, FI_FRAME, FI_NOMOVEWITHOWNER, FI_OWNERHIDE,
    FS_NOMOVEWITHOWNER, QW_FRAMEOWNER, QW_PARENT, SWP_HIDE, SWP_MAXIMIZE, SWP_MINIMIZE,
    SWP_MOVE, SWP_NOADJUST, SWP_NOREDRAW, SWP_RESTORE, SWP_SHOW, SWP_SIZE, SWP_ZORDER, WINDOW_CAPACITY,
    WM_OWNERPOSCHANGE,
};

use super::{frame_flags, FCF_NOMOVEWITHOWNER};
use super::super::{
    begin_enum_windows, call_local_window, current_owned_position, end_enum_windows,
    get_next_window, lock_window, query_window, query_window_data, registered_process_window,
};

pub(in crate::pmwin_abi) mod transport;

pub(super) fn frame_info(thread: &Thread<'_>, hwnd: u32) -> u32 {
    const WS_DISABLED: u32 = 0x4000_0000;
    let Some(style) = query_window_data(thread, hwnd, -2, 4) else { return 0; };
    let mut flags = FI_FRAME | FI_OWNERHIDE;
    if style & WS_DISABLED == 0 { flags |= FI_ACTIVATEOK; }
    if style & FS_NOMOVEWITHOWNER != 0 || frame_flags(thread, hwnd).is_some_and(|flags| flags & FCF_NOMOVEWITHOWNER != 0) {
        flags |= FI_NOMOVEWITHOWNER;
    }
    flags
}

pub(super) fn adjust_owned_windows(thread: &mut Thread<'_>, root: WindowPos, handle: u32) {
    let parent = query_window(thread, root.window, QW_PARENT, 0);
    if parent == 0 { return; }
    let enumeration = begin_enum_windows(thread, parent);
    if enumeration == 0 { return; }
    let mut siblings = [(0, 0); WINDOW_CAPACITY];
    let mut count = 0;
    for (hwnd, owner) in &mut siblings {
        let sibling = get_next_window(thread, enumeration);
        if sibling == 0 { break; }
        if sibling != root.window && registered_process_window(None, sibling, None).is_some() {
            *owner = query_window(thread, sibling, QW_FRAMEOWNER, 0);
            *hwnd = sibling;
        }
        lock_window(thread, sibling, 0);
        count += 1;
    }
    end_enum_windows(thread, enumeration);
    let siblings = &mut siblings[..count];
    if !siblings.iter().any(|&(hwnd, owner)| hwnd != 0 && owner == root.window) { return; }

    let mut owners = [0; WINDOW_CAPACITY];
    owners[0] = root.window;
    let mut total = 1;
    let mut saved = Buffer::new();
    let mut index = 0;
    while index < total {
        let owner = owners[index];
        index += 1;
        for (hwnd, _) in siblings.iter_mut().filter(|(hwnd, candidate_owner)| *hwnd != 0 && *candidate_owner == owner) {
            let window = core::mem::take(hwnd);
            let Some(current) = current_owned_position(thread, window) else {
                thread.reject_frame_positions(handle);
                return;
            };
            let mut next = WindowPos { flags: SWP_MOVE | SWP_SIZE, ..current };
            if thread.window_proc(window).is_some() {
                call_local_window(thread, window, WM_OWNERPOSCHANGE, core::ptr::from_mut(&mut next) as usize,
                    core::ptr::from_ref(&root) as usize);
            } else {
                let mut positions = [next, root];
                if transport::call(thread, root.window, window, WM_OWNERPOSCHANGE, &mut positions).is_none() {
                    thread.reject_frame_positions(handle);
                    return;
                }
                next = positions[0];
            }
            next.window = window;
            next.flags &= SWP_MOVE | SWP_SIZE | SWP_ZORDER | SWP_SHOW | SWP_HIDE | SWP_NOADJUST | SWP_NOREDRAW;
            if next.flags != 0 && saved.extend(&[next]).is_err() {
                thread.reject_frame_positions(handle);
                return;
            }
            owners[total] = window;
            total += 1;
        }
    }
    if !thread.save_frame_positions(handle, &saved) { thread.reject_frame_positions(handle); }
}

pub(super) fn adjust_owned_position(thread: &Thread<'_>, next: &mut WindowPos, owner: WindowPos) {
    let Some(old_owner) = current_owned_position(thread, owner.window) else { return; };
    let current = *next;
    let info = frame_info(thread, next.window);
    next.flags = 0;
    if info & FI_OWNERHIDE != 0 {
        if owner.flags & (SWP_HIDE | SWP_MINIMIZE) != 0 {
            next.flags |= SWP_HIDE;
        } else if owner.flags & (SWP_SHOW | SWP_MAXIMIZE | SWP_RESTORE) != 0 {
            next.flags |= SWP_SHOW;
        }
    }
    if info & (FI_FRAME | FI_NOMOVEWITHOWNER) == FI_FRAME && (owner.flags | old_owner.flags) & SWP_MINIMIZE == 0 {
        let x = i64::from(current.x) + i64::from(owner.x) - i64::from(old_owner.x);
        let y = i64::from(current.y) + i64::from(owner.y) + i64::from(owner.height)
            - i64::from(old_owner.y) - i64::from(old_owner.height);
        next.x = x.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
        next.y = y.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
        if (next.x, next.y) != (current.x, current.y) { next.flags |= SWP_MOVE; }
    }
}
