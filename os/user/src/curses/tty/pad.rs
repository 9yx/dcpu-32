//! Off-screen windows projected onto the virtual screen.
use core::{ffi::c_int, ptr, slice};

use super::{cells_mut, doupdate, screen, wadd_wch, waddch, wrefresh, CChar, Grid, Placement, Screen, Viewport, Window, ERR, OK};

#[no_mangle]
pub unsafe extern "C" fn newpad(rows: c_int, cols: c_int) -> *mut Window {
    if rows <= 0 || cols <= 0 || unsafe { screen() }.is_none() {
        return ptr::null_mut();
    }
    Grid::new(rows as usize, cols as usize)
        .map_or(ptr::null_mut(), |grid| Window::allocate(grid, Placement::Pad(None)))
}

#[no_mangle]
pub unsafe extern "C" fn subpad(
    parent: *mut Window, rows: c_int, cols: c_int, row: c_int, col: c_int,
) -> *mut Window {
    let Some(pad) = (unsafe { parent.as_mut() }) else {
        return ptr::null_mut();
    };
    if !matches!(pad.placement, Placement::Pad(_)) {
        return ptr::null_mut();
    }
    let Some((grid, offset)) = pad.grid.subgrid(rows, cols, row, col) else {
        return ptr::null_mut();
    };
    let child = Window::with_cells(grid, Placement::Pad(None), unsafe { pad.cells.add(offset) }, parent);
    if !child.is_null() {
        pad.children += 1;
    }
    child
}

impl Screen {
    fn stage_pad(&mut self, pad: &mut Window, view: Viewport) {
        let pending = unsafe { cells_mut(self.pending, self.grid) };
        let cells = unsafe { slice::from_raw_parts(pad.cells, pad.grid.storage_len()) };
        for offset in 0..view.rows {
            let source = pad.grid.offset(view.source.0 + offset, view.source.1);
            let target = (view.target.0 + offset) * self.grid.cols + view.target.1;
            pending[target..target + view.cols].copy_from_slice(&cells[source..source + view.cols]);
        }
        self.cursor = if pad.leave_cursor { None } else { view.map_cursor(pad.grid) };
        self.clear |= core::mem::take(&mut pad.clear_on_refresh);
        pad.placement = Placement::Pad(Some(view));
        pad.dirty = 0..0;
    }
}

#[no_mangle]
pub unsafe extern "C" fn pnoutrefresh(
    pad: *mut Window, pad_row: c_int, pad_col: c_int, top: c_int, left: c_int, bottom: c_int, right: c_int,
) -> c_int {
    let (Some(pad), Some(screen)) = (unsafe { pad.as_mut() }, unsafe { screen() }) else {
        return ERR;
    };
    if !matches!(pad.placement, Placement::Pad(_)) {
        return ERR;
    }
    let Some(view) = Viewport::new(pad.grid, screen.grid, [pad_row, pad_col, top, left, bottom, right]) else {
        return ERR;
    };
    screen.stage_pad(pad, view);
    OK
}

#[no_mangle]
pub unsafe extern "C" fn prefresh(
    pad: *mut Window, pad_row: c_int, pad_col: c_int, top: c_int, left: c_int, bottom: c_int, right: c_int,
) -> c_int {
    if unsafe { pnoutrefresh(pad, pad_row, pad_col, top, left, bottom, right) } == ERR {
        return ERR;
    }
    unsafe { doupdate() }
}

unsafe fn echo(window: *mut Window, put: impl FnOnce() -> c_int) -> c_int {
    let Some(placement) = unsafe { window.as_ref() }.map(|window| window.placement) else {
        return ERR;
    };
    if matches!(placement, Placement::Pad(None)) || put() == ERR {
        return ERR;
    }
    if let Placement::Pad(Some(view)) = placement {
        let Some(screen) = (unsafe { screen() }) else {
            return ERR;
        };
        screen.stage_pad(unsafe { &mut *window }, view);
        unsafe { doupdate() }
    } else {
        unsafe { wrefresh(window) }
    }
}

#[no_mangle]
pub unsafe extern "C" fn pechochar(window: *mut Window, cell: u32) -> c_int {
    unsafe { echo(window, || waddch(window, cell)) }
}

#[no_mangle]
pub unsafe extern "C" fn pecho_wchar(window: *mut Window, cell: *const CChar) -> c_int {
    unsafe { echo(window, || wadd_wch(window, cell)) }
}
