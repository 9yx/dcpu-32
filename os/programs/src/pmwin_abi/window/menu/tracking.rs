use dcpu32_win_user::{
    pmwin::{
        MenuItemInfo, RectL, Thread, WindowPos, FID_SYSMENU, HLPM_MENU, HWND_DESKTOP, HWND_OBJECT, HWND_TOP, QW_OWNER, QW_PARENT,
        SWP_MOVE, SWP_NOADJUST, SWP_SHOW, SWP_SIZE, SWP_ZORDER, WINDOW_CAPACITY, WM_COMMAND,
        WM_HELP, WM_INITMENU, WM_MENUEND, WM_MENUSELECT, WM_SYSCOMMAND,
    },
    Point,
};

use super::{edit_menu, items, paint, position, Item, MID_ERROR, WINDOWS};
use super::super::{
    alloc::vec::Vec, invalidate_rect, is_window_visible, map_window_points, query_capture,
    query_focus, query_sys_value, query_window, query_window_rect, query_window_ushort,
    set_capture, set_focus, set_parent, set_window_pos, show_window, window_from_id,
};
use super::super::super::{post_window, send_window};

const KC_ALT: usize = 0x0020;
const KC_KEYUP: usize = 0x0040;
const KC_LONEKEY: usize = 0x0100;
const VK_ENTER: u16 = 8;
const VK_ALT: u16 = 0x0b;
const VK_ESC: u16 = 0x0f;
const VK_SPACE: u16 = 0x10;
const VK_LEFT: u16 = 0x15;
const VK_UP: u16 = 0x16;
const VK_RIGHT: u16 = 0x17;
const VK_DOWN: u16 = 0x18;
const VK_F10: u16 = 0x29;
const WM_MOUSEMOVE: u32 = 0x70;
const WM_BUTTON1DOWN: u32 = 0x71;
const MIS_SYSCOMMAND: u16 = 0x0040;
const MIS_HELP: u16 = 0x0080;
const CMDSRC_MENU: u32 = 2;
const QWS_ID: i16 = -1;
const SV_CXSCREEN: i16 = 20;
const SV_CYSCREEN: i16 = 21;

#[derive(Default)]
pub(in crate::pmwin_abi) struct Tracking {
    input: Option<Input>,
    popups: Vec<u32>,
    opening_popup: bool,
}

#[derive(Clone, Copy)]
struct Input {
    previous_focus: u32,
    captured: bool,
}

fn mode<T>(hwnd: u32, action: impl FnOnce(&mut Option<Tracking>) -> T) -> Option<T> {
    WINDOWS.with_table(|table| {
        let entry = table.procedures.iter_mut().flatten()
            .find(|entry| entry.hwnd == hwnd && entry.menu.is_some())?;
        Some(action(&mut entry.menu_tracking))
    }).flatten()
}

fn active_root(hwnd: u32) -> Option<u32> {
    WINDOWS.with_table(|table| {
        let entry = table.procedures.iter().flatten().find(|entry| {
            entry.menu_tracking.as_ref().is_some_and(|mode| {
                mode.input.is_some() && (entry.hwnd == hwnd || mode.popups.contains(&hwnd))
            })
        })?;
        Some(entry.hwnd)
    }).flatten()
}

fn current(root: u32) -> u32 {
    mode(root, |mode| mode.as_ref().and_then(|mode| mode.popups.last().copied()))
        .flatten().unwrap_or(root)
}

fn selected(items: &[Item]) -> Option<usize> {
    items.iter().position(|item| item.info.attributes & paint::MIA_HILITED != 0)
}

pub(super) fn selected_id(hwnd: u32) -> usize {
    edit_menu(hwnd, |items| {
        selected(items).map_or(MID_ERROR, |index| usize::from(items[index].info.id))
    }).unwrap_or(MID_ERROR)
}

fn mark(thread: &Thread<'_>, hwnd: u32, index: Option<usize>) -> Option<MenuItemInfo> {
    let (info, changed) = edit_menu(hwnd, |items| {
        let before = selected(items);
        for (i, item) in items.iter_mut().enumerate() {
            item.info.attributes &= !paint::MIA_HILITED;
            if Some(i) == index { item.info.attributes |= paint::MIA_HILITED; }
        }
        (index.and_then(|index| items.get(index)).map(|item| item.info), index != before)
    })?;
    if changed { invalidate_rect(thread, hwnd, None, 0); }
    info
}

fn available(item: &Item) -> bool {
    item.info.style & paint::MIS_SEPARATOR == 0 && item.info.attributes & paint::MIA_DISABLED == 0
}

pub(super) fn selectable_item(thread: &Thread<'_>, hwnd: u32, first: usize) -> bool {
    let Some((mut menu, index)) = position(hwnd, first as u16, (first >> 16) as u16 != 0) else { return false; };
    if edit_menu(menu, |items| items.get(index).is_some_and(available)) != Some(true) {
        return false;
    }

    // An open, tracked submenu remains accessible if its heading is disabled.
    for _ in 0..WINDOW_CAPACITY {
        if active_root(menu).is_some() { return true; }
        let owner = query_window(thread, menu, QW_OWNER, 0);
        match edit_menu(owner, |items| items.iter().find(|item| item.submenu() == menu).map(available)).flatten() {
            Some(true) => menu = owner,
            Some(false) => return false,
            None => return true,
        }
    }
    false
}

fn neighbor(hwnd: u32, step: i32) -> Option<usize> {
    edit_menu(hwnd, |items| {
        let len = items.len() as i32;
        if len == 0 { return None; }
        let start = selected(items).map_or(if step > 0 { -1 } else { 0 }, |i| i as i32);
        (1..=len).map(|offset| (start + step * offset).rem_euclid(len) as usize)
            .find(|&index| available(&items[index]))
    }).flatten()
}

fn find_mnemonic(hwnd: u32, character: u8) -> Option<usize> {
    if character == 0 { return None; }
    edit_menu(hwnd, |items| items.iter().position(|item| available(item) && paint::mnemonic(item, character)))
        .flatten()
}

fn notify_menu(thread: &mut Thread<'_>, root: u32, menu: u32, message: u32) {
    let owner = query_window(thread, root, QW_OWNER, 0);
    if owner != 0 {
        let id = query_window_ushort(thread, menu, QWS_ID);
        send_window(thread, owner, message as u16, usize::from(id), menu as usize);
    }
}

fn unmap_popup(thread: &mut Thread<'_>, hwnd: u32) {
    if thread.window_child_allowed(hwnd) {
        show_window(thread, hwnd, 0);
        set_parent(thread, hwnd, HWND_OBJECT, 1);
    }
    mark(thread, hwnd, None);
}

fn close_to(thread: &mut Thread<'_>, root: u32, keep: u32) {
    while let Some(popup) = mode(root, |mode| {
        let popups = &mut mode.as_mut()?.popups;
        if popups.last() == Some(&keep) { return None; }
        popups.pop()
    }).flatten() {
        unmap_popup(thread, popup);
    }
}

pub(super) fn begin(thread: &mut Thread<'_>, hwnd: u32, show_submenu: bool, resume: bool) -> usize {
    if active_root(hwnd).is_some() { return 1; }
    if is_window_visible(thread, hwnd) == 0 { return 0; }
    let capture = query_capture(thread, HWND_DESKTOP, 0);
    if capture != 0 && capture != hwnd { return 0; }
    let input = Input { previous_focus: query_focus(thread, HWND_DESKTOP, 0), captured: capture == 0 };
    if mode(hwnd, |mode| mode.get_or_insert_with(Tracking::default).input = Some(input)).is_none() {
        return 0;
    }
    if (input.captured && set_capture(thread, HWND_DESKTOP, hwnd) == 0)
        || set_focus(thread, HWND_DESKTOP, hwnd) == 0
    {
        end(thread, hwnd, true, true);
        return 0;
    }
    if !resume {
        close_to(thread, hwnd, hwnd);
        notify_menu(thread, hwnd, hwnd, WM_INITMENU);
    }
    if active_root(hwnd) != Some(hwnd) { return 0; }
    let menu = current(hwnd);
    let item = edit_menu(menu, |items| selected(items)).flatten().or_else(|| neighbor(menu, 1));
    if let Some(index) = item {
        if let Some(item) = mark(thread, menu, Some(index)) {
            if show_submenu && item.submenu != 0 { open_popup(thread, hwnd, menu, index, item.submenu); }
        }
    }
    1
}

pub(super) fn end(thread: &mut Thread<'_>, root: u32, dismiss: bool, restore: bool) {
    let Some((input, closed)) = mode(root, |mode| {
        if dismiss {
            let mode = mode.take()?;
            Some((mode.input, Some(mode.popups)))
        } else {
            Some((mode.as_mut()?.input.take(), None))
        }
    }).flatten() else { return; };
    if let Some(popups) = closed {
        for popup in popups.into_iter().rev() {
            unmap_popup(thread, popup);
        }
        mark(thread, root, None);
    }
    if let Some(input) = input {
        if input.captured && query_capture(thread, HWND_DESKTOP, 0) == root {
            set_capture(thread, HWND_DESKTOP, 0);
        }
        if restore && query_focus(thread, HWND_DESKTOP, 0) == root {
            set_focus(thread, HWND_DESKTOP, input.previous_focus);
        }
    }
    if dismiss { notify_menu(thread, root, root, WM_MENUEND); }
}

pub(super) fn end_from(thread: &mut Thread<'_>, hwnd: u32, dismiss: bool) {
    end(thread, active_root(hwnd).unwrap_or(hwnd), dismiss, true);
}

pub(super) fn detach_popup(thread: &mut Thread<'_>, hwnd: u32) {
    let parent = WINDOWS.with_table(|table| {
        table.procedures.iter().flatten().find_map(|entry| {
            let popups = &entry.menu_tracking.as_ref()?.popups;
            let index = popups.iter().position(|&popup| popup == hwnd)?;
            Some((entry.hwnd, if index == 0 { entry.hwnd } else { popups[index - 1] }))
        })
    }).flatten();
    if let Some((root, keep)) = parent {
        close_to(thread, root, keep);
    }
}

pub(super) fn destroyed(thread: &mut Thread<'_>, hwnd: u32) {
    detach_popup(thread, hwnd);
    end(thread, hwnd, true, false);
}

fn open_popup(thread: &mut Thread<'_>, root: u32, menu: u32, index: usize, hwnd: u32) {
    if mode(root, |mode| {
        let Some(mode) = mode.as_mut().filter(|mode| !mode.opening_popup) else { return false; };
        mode.opening_popup = true;
        true
    }) != Some(true) { return; }
    show_popup(thread, root, menu, index, hwnd);
    mode(root, |mode| {
        if let Some(mode) = mode { mode.opening_popup = false; }
    });
}

fn show_popup(thread: &mut Thread<'_>, root: u32, menu: u32, index: usize, hwnd: u32) {
    if mode(root, |mode| {
        let state = mode.as_ref()?;
        let next = if menu == root { 0 } else { state.popups.iter().position(|&popup| popup == menu)? + 1 };
        Some(state.popups.get(next) == Some(&hwnd))
    }).flatten() == Some(true) { return; }
    close_to(thread, root, menu);
    if mode(root, |mode| {
        mode.as_mut().is_some_and(|mode| mode.popups.len() < WINDOW_CAPACITY - 1 && mode.popups.try_reserve(1).is_ok())
    }) != Some(true) { return; }
    notify_menu(thread, root, hwnd, WM_INITMENU);
    if active_root(root) != Some(root) || thread.window_proc(hwnd).is_none() { return; }
    super::measure_owner_items(thread, hwnd);
    let mut bounds = RectL::EMPTY;
    if query_window_rect(thread, menu, Some(&mut bounds)) == 0 { return; }
    let bar = paint::actionbar(thread, menu);
    let row = paint::row_height();
    let Some((rect, size)) = WINDOWS.with_table(|table| {
        let (item, rect) = paint::layout(items(table, menu)?, bounds, bar, row).nth(index)?;
        if item.submenu() != hwnd { return None; }
        Some((rect, paint::popup_size(items(table, hwnd)?, row)))
    }).flatten() else { return; };
    let screen = Point::new(query_sys_value(HWND_DESKTOP, SV_CXSCREEN), query_sys_value(HWND_DESKTOP, SV_CYSCREEN));
    if screen.x <= 0 || screen.y <= 0 { return; }
    let width = size.x.min(screen.x);
    let height = size.y.min(screen.y);
    let mut origin = if bar { Point::new(rect.left, rect.bottom - height) }
        else { Point::new(rect.right, rect.top - height) };
    if unsafe { map_window_points(thread, menu, HWND_DESKTOP, &mut origin, 1) } == 0 { return; }
    if bar && origin.y < 0 {
        origin.y += height + rect.top - rect.bottom;
    }
    let pos = WindowPos {
        x: origin.x.clamp(0, screen.x - width), y: origin.y.clamp(0, screen.y - height),
        window: hwnd, width, height, behind: HWND_TOP,
        flags: SWP_MOVE | SWP_SIZE | SWP_ZORDER | SWP_SHOW | SWP_NOADJUST,
        ..WindowPos::default()
    };
    if set_parent(thread, hwnd, HWND_DESKTOP, 1) == 0 { return; }
    let shown = set_window_pos(thread, &pos) != 0;
    if !shown || mode(root, |mode| {
        let Some(mode) = mode.as_mut().filter(|mode| mode.input.is_some()) else { return false; };
        mode.popups.push(hwnd);
        true
    }) != Some(true) {
        unmap_popup(thread, hwnd);
        return;
    }
    mark(thread, hwnd, neighbor(hwnd, 1));
}

fn choose(thread: &mut Thread<'_>, root: u32, menu: u32, index: usize, invoke: bool, mouse: bool) -> usize {
    let Some(item) = mark(thread, menu, Some(index)) else { return 0; };
    let owner = query_window(thread, root, QW_OWNER, 0);
    let post = invoke && item.submenu == 0;
    let notify = usize::from(item.id) | (usize::from(post) << 16);
    let allowed = owner != 0 && send_window(thread, owner, WM_MENUSELECT as u16, notify, menu as usize) != 0;
    if active_root(root) != Some(root) { return 1; }
    if invoke && item.submenu != 0 {
        open_popup(thread, root, menu, index, item.submenu);
    } else if post && allowed && edit_menu(menu, |items| {
        selected(items).is_some_and(|index| {
            let selected = &items[index];
            selected.info.id == item.id && selected.info.style == item.style
                && selected.info.submenu == 0 && available(selected)
        })
    }) == Some(true) {
        let msg = if item.style & MIS_SYSCOMMAND != 0 { WM_SYSCOMMAND }
            else if item.style & MIS_HELP != 0 { WM_HELP }
            else { WM_COMMAND };
        let source = CMDSRC_MENU | (u32::from(mouse) << 16);
        if post_window(thread, owner, msg as u16, u32::from(item.id), source) != 0 {
            end(thread, root, true, true);
        }
    }
    1
}

pub(super) fn select(thread: &mut Thread<'_>, hwnd: u32, first: usize, invoke: bool) -> usize {
    let id = first as u16;
    if usize::from(id) == MID_ERROR {
        mark(thread, hwnd, None);
        if let Some(root) = active_root(hwnd) { close_to(thread, root, hwnd); }
        return 1;
    }
    let Some((menu, index)) = position(hwnd, id, (first >> 16) as u16 != 0) else { return 0; };
    if let Some(root) = active_root(hwnd) {
        choose(thread, root, menu, index, invoke, false)
    } else {
        usize::from(mark(thread, menu, Some(index)).is_some())
    }
}

pub(in crate::pmwin_abi) fn activate_key(thread: &mut Thread<'_>, menu: u32, flags: usize, key: usize) -> bool {
    if (flags & KC_KEYUP == 0 && (key >> 16) as u16 == VK_F10)
        || (flags & (KC_KEYUP | KC_LONEKEY) == (KC_KEYUP | KC_LONEKEY) && (key >> 16) as u16 == VK_ALT)
    {
        return begin(thread, menu, false, false) != 0;
    }
    if flags & (KC_ALT | KC_KEYUP) == KC_ALT {
        if let Some(index) = find_mnemonic(menu, key as u8) {
            return begin(thread, menu, false, false) != 0 && choose(thread, menu, menu, index, true, false) != 0;
        }
    }
    false
}

pub(in crate::pmwin_abi) fn activate_for_child(
    thread: &mut Thread<'_>, hwnd: u32, flags: usize, key: usize,
) -> bool {
    let vk = (key >> 16) as u16;
    if flags & KC_ALT == 0 && !matches!(vk, VK_ALT | VK_F10) { return false; }
    let mut parent = hwnd;
    for _ in 0..WINDOW_CAPACITY {
        parent = query_window(thread, parent, QW_PARENT, 0);
        if parent == 0 || thread.window_proc(parent).is_none() { break; }
        let menu = window_from_id(thread, parent, FID_SYSMENU + 3);
        if menu != 0 && menu != hwnd {
            return activate_key(thread, menu, flags, key);
        }
    }
    false
}

pub(super) fn key(thread: &mut Thread<'_>, hwnd: u32, flags: usize, key: usize) -> usize {
    let Some(root) = active_root(hwnd) else { return usize::from(activate_key(thread, hwnd, flags, key)); };
    if flags & KC_KEYUP != 0 { return 1; }
    let menu = current(root);
    let key_id = (key >> 16) as u16;
    if key_id == 0x20 { return help(thread, menu); }
    if let Some(index) = find_mnemonic(menu, key as u8) {
        return choose(thread, root, menu, index, true, false);
    }
    if key_id == VK_ESC || (key_id == VK_LEFT && menu != root) {
        let keep = mode(root, |mode| {
            let popups = &mode.as_ref()?.popups;
            popups.len().checked_sub(2).and_then(|index| popups.get(index).copied())
        }).flatten().unwrap_or(root);
        if menu == root { end(thread, root, true, true); } else { close_to(thread, root, keep); }
        return 1;
    }
    let step = match (key_id, menu == root) {
        (VK_LEFT, true) | (VK_UP, false) => -1,
        (VK_RIGHT, true) | (VK_DOWN, false) => 1,
        _ => 0,
    };
    if step != 0 {
        return neighbor(menu, step).map_or(1, |index| choose(thread, root, menu, index, false, false));
    }
    let enter = matches!(key_id, VK_ENTER | VK_SPACE);
    if enter || (key_id == VK_DOWN && menu == root) || key_id == VK_RIGHT {
        if let Some(index) = edit_menu(menu, |items| {
            selected(items).filter(|&index| enter || items[index].submenu() != 0)
        }).flatten() {
            return choose(thread, root, menu, index, true, false);
        }
    }
    1
}

pub(super) fn help(thread: &mut Thread<'_>, hwnd: u32) -> usize {
    let menu = active_root(hwnd).map_or(hwnd, current);
    let topic = u32::from(query_window_ushort(thread, menu, QWS_ID));
    let mut bounds = RectL::EMPTY;
    if query_window_rect(thread, menu, Some(&mut bounds)) == 0 { return 0; }
    let bar = paint::actionbar(thread, menu);
    let height = paint::row_height();
    let (subtopic, area) = WINDOWS.with_table(|table| {
        let items = items(table, menu)?;
        let (item, rect) = paint::layout(items, bounds, bar, height).nth(selected(items)?)?;
        Some((u32::from(item.info.id), rect))
    }).flatten().unwrap_or((u32::MAX, bounds));
    usize::from(super::super::help::call(thread, HLPM_MENU, topic, subtopic, menu, Some(area)))
}

fn hit(thread: &Thread<'_>, root: u32, source: u32, first: usize) -> Option<(u32, usize)> {
    let mut windows = [0; WINDOW_CAPACITY];
    windows[0] = root;
    let count = mode(root, |mode| {
        let Some(mode) = mode.as_ref() else { return 1; };
        windows[1..1 + mode.popups.len()].copy_from_slice(&mode.popups);
        1 + mode.popups.len()
    }).unwrap_or(1);
    let row = paint::row_height();
    for &menu in windows[..count].iter().rev() {
        let mut point = Point::new(i32::from(first as i16), i32::from((first >> 16) as i16));
        if source != menu && unsafe { map_window_points(thread, source, menu, &mut point, 1) } == 0 { continue; }
        let mut bounds = RectL::EMPTY;
        if query_window_rect(thread, menu, Some(&mut bounds)) == 0
            || point.x < bounds.left || point.x >= bounds.right || point.y < bounds.bottom || point.y >= bounds.top
        { continue; }
        let bar = paint::actionbar(thread, menu);
        return WINDOWS.with_table(|table| {
            paint::layout(items(table, menu)?, bounds, bar, row).position(|(item, rect)| {
                available(item) && point.x >= rect.left && point.x < rect.right
                    && point.y >= rect.bottom && point.y < rect.top
            }).map(|index| (menu, index))
        }).flatten();
    }
    None
}

pub(super) fn pointer(thread: &mut Thread<'_>, hwnd: u32, message: u32, position: usize) -> usize {
    let active = active_root(hwnd);
    if active.is_none() && (message != WM_BUTTON1DOWN || hit(thread, hwnd, hwnd, position).is_none()) { return 0; }
    let root = active.unwrap_or(hwnd);
    if active.is_none() && begin(thread, root, false, false) == 0 { return 0; }
    let Some((menu, index)) = hit(thread, root, hwnd, position) else {
        if message != WM_MOUSEMOVE { end(thread, root, true, true); }
        return 0;
    };
    let submenu = edit_menu(menu, |items| items[index].submenu()).unwrap_or_default();
    if message == WM_MOUSEMOVE && edit_menu(menu, |items| selected(items)).flatten() == Some(index) {
        return 1;
    }
    if submenu == 0 { close_to(thread, root, menu); }
    choose(thread, root, menu, index, submenu != 0 || !matches!(message, WM_MOUSEMOVE | WM_BUTTON1DOWN), true)
}
