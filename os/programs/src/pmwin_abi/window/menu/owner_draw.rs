use dcpu32_gpi::{Gpi, Rect};
use dcpu32_win_user::{
    pmwin::{MenuItemInfo, OwnerItem, RectL, Thread, HWND_DESKTOP, QW_OWNER, WINDOW_CAPACITY, WM_DRAWITEM, WM_MEASUREITEM},
    Point,
};

use super::{edit_menu, paint::MIA_HILITED, WINDOWS};
use super::super::{alloc::{boxed::Box, vec::Vec}, get_screen_ps, query_window, query_window_ushort, release_ps};
use super::super::super::send_window;

pub(super) const MIS_OWNERDRAW: u16 = 8;
const QWS_ID: i16 = -1;

pub(super) struct Callback(u32);

impl Callback {
    pub(super) fn acquire(menu: u32) -> Option<Self> {
        WINDOWS.with_table(|table| {
            let entry = table.procedures.iter_mut().flatten().find(|entry| entry.hwnd == menu)?;
            if entry.menu_owner_callback { return None; }
            entry.menu_owner_callback = true;
            Some(Self(menu))
        }).flatten()
    }
}

impl Drop for Callback {
    fn drop(&mut self) {
        WINDOWS.with_table(|table| {
            if let Some(entry) = table.procedures.iter_mut().flatten().find(|entry| entry.hwnd == self.0) {
                entry.menu_owner_callback = false;
            }
        });
    }
}

pub(super) fn owner(thread: &Thread<'_>, mut hwnd: u32) -> Option<u32> {
    for _ in 0..WINDOW_CAPACITY {
        hwnd = query_window(thread, hwnd, QW_OWNER, 0);
        thread.window_proc(hwnd)?;
        if edit_menu(hwnd, |_| ()).is_none() {
            return Some(hwnd);
        }
    }
    None
}

fn request(menu: u32, hps: *mut (), item: MenuItemInfo, old: u16, rect: RectL) -> OwnerItem {
    OwnerItem {
        window: menu,
        presentation_space: hps,
        state: item.attributes & MIA_HILITED,
        attributes: item.attributes & !MIA_HILITED,
        old_state: old & MIA_HILITED,
        old_attributes: old & !MIA_HILITED,
        rect,
        id: item.id,
        handle: item.handle,
    }
}

pub(super) fn measure(thread: &mut Thread<'_>, menu: u32) {
    let Some(pending) = edit_menu(menu, |items| {
        let pending = items.iter().filter(|item| item.info.style & MIS_OWNERDRAW != 0 && item.owner_size.is_none());
        let mut work = Vec::new();
        work.try_reserve_exact(pending.clone().count()).ok()?;
        work.extend(pending.map(|item| item.info));
        Some(work)
    }).flatten() else { return; };
    if pending.is_empty() { return; }
    let Some(_callback) = Callback::acquire(menu) else { return; };
    let Some(owner) = owner(thread, menu) else { return; };
    let id = usize::from(query_window_ushort(thread, menu, QWS_ID));
    let mut slot = Box::write(Box::new_uninit(), dcpu32_gpi::device::CachedWindowPs::default());
    let ps = get_screen_ps(HWND_DESKTOP, Some(&mut slot));
    for item in pending {
        let current = edit_menu(menu, |items| {
            items.get(item.position as usize).is_some_and(|entry| entry.info == item && entry.owner_size.is_none())
        });
        if current != Some(true) { continue; }
        let mut data = request(menu, ps, item, item.attributes, RectL::EMPTY);
        let height = send_window(thread, owner, WM_MEASUREITEM as u16, id, core::ptr::from_mut(&mut data) as usize);
        let width = data.rect.right.saturating_sub(data.rect.left).clamp(0, i32::from(i16::MAX));
        let height = if (height as i16) > 0 { i32::from(height as i16) }
            else { data.rect.top.saturating_sub(data.rect.bottom).clamp(0, i32::from(i16::MAX)) };
        if width == 0 && height == 0 { continue; }
        edit_menu(menu, |items| {
            if let Some(entry) = items.get_mut(item.position as usize).filter(|entry| entry.info == item) {
                entry.owner_size = Some(Point::new(width, height));
            }
        });
    }
    if !ps.is_null() { release_ps(ps, Some(&mut slot)); }
}

pub(super) fn draw(
    thread: &mut Thread<'_>, ps: &mut Gpi<'_>, owner: u32, menu: u32, id: u16,
    item: MenuItemInfo, old: u16, rect: RectL,
) -> bool {
    let Ok(saved) = ps.save() else { return false; };
    let clip = Rect::new(rect.left, rect.bottom, rect.right, rect.top);
    let drawn = if ps.set_clip(clip).is_ok() {
        let mut data = request(menu, core::ptr::from_mut(ps).cast(), item, old, rect);
        send_window(thread, owner, WM_DRAWITEM as u16, usize::from(id), core::ptr::from_mut(&mut data) as usize) != 0
    } else {
        false
    };
    let _ = ps.restore(saved);
    drawn
}
