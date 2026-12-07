//! Shared storage and refresh state for Curses window hierarchies.
use core::{ffi::c_int, ptr, slice};

use super::{Placement, Screen, Window, ERR, OK};

impl Window {
    pub(super) unsafe fn derive(
        parent: *mut Self, rows: c_int, cols: c_int, row: c_int, col: c_int,
    ) -> *mut Self {
        let Some(window) = (unsafe { parent.as_mut() }) else {
            return ptr::null_mut();
        };
        let Some((grid, offset)) = window.grid.subgrid(rows, cols, row, col) else {
            return ptr::null_mut();
        };
        let origin = (row as usize, col as usize);
        let placement = match window.placement {
            Placement::Window(top, left) => Placement::Window(top + origin.0, left + origin.1),
            Placement::Pad(_) => Placement::Pad(None),
        };
        let child = Self::with_cells(grid, placement, unsafe { window.cells.add(offset) }, window.owner, parent, origin);
        if let Some(child_window) = unsafe { child.as_mut() } {
            child_window.physical = window.physical;
            child_window.next_sibling = window.first_child;
            window.first_child = child;
        }
        child
    }

    unsafe fn remap_subtree(root: *mut Self) {
        let mut current = root;
        unsafe {
            loop {
                let window = &mut *current;
                let parent = &*window.parent;
                let (row, col) = window.parent_origin;
                window.cells = parent.cells.add(parent.grid.offset(row, col));
                window.touch();

                if !window.first_child.is_null() {
                    current = window.first_child;
                    continue;
                }
                // Ascend until there is another sibling inside this subtree.
                while current != root && (*current).next_sibling.is_null() {
                    current = (*current).parent;
                }
                if current == root {
                    return;
                }
                current = (*current).next_sibling;
            }
        }
    }

    fn touch(&mut self) {
        self.dirty_lines_mut().fill(true);
    }

    fn sync_up(&self) {
        let mut ancestor = self.parent;
        while let Some(window) = unsafe { ancestor.as_mut() } {
            window.touch();
            ancestor = window.parent;
        }
    }

    pub(super) fn sync_change(&self) {
        if self.sync_on_change {
            self.sync_up();
        }
    }

    pub(super) fn sync_down(&mut self) {
        let mut ancestor = self.parent;
        while let Some(window) = unsafe { ancestor.as_ref() } {
            if window.dirty_lines().contains(&true) {
                self.touch();
                return;
            }
            ancestor = window.parent;
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn derwin(
    parent: *mut Window, rows: c_int, cols: c_int, row: c_int, col: c_int,
) -> *mut Window {
    unsafe { Window::derive(parent, rows, cols, row, col) }
}

#[no_mangle]
pub unsafe extern "C" fn subwin(
    parent: *mut Window, rows: c_int, cols: c_int, row: c_int, col: c_int,
) -> *mut Window {
    let Some(Placement::Window(top, left)) = (unsafe { parent.as_ref() }).map(|window| window.placement) else {
        return ptr::null_mut();
    };
    if row < top as c_int || col < left as c_int {
        return ptr::null_mut();
    }
    unsafe { derwin(parent, rows, cols, row - top as c_int, col - left as c_int) }
}

#[no_mangle]
pub unsafe extern "C" fn mvderwin(window: *mut Window, row: c_int, col: c_int) -> c_int {
    let Some(derived) = (unsafe { window.as_mut() }) else {
        return ERR;
    };
    let Some(parent) = (unsafe { derived.parent.as_ref() }) else {
        return ERR;
    };
    if parent.grid.subgrid(derived.grid.rows as c_int, derived.grid.cols as c_int, row, col).is_none() {
        return ERR;
    }
    derived.sync_up();
    derived.parent_origin = (row as usize, col as usize);
    unsafe { Window::remap_subtree(window) };
    OK
}

#[no_mangle]
pub unsafe extern "C" fn mvwin(window: *mut Window, row: c_int, col: c_int) -> c_int {
    let Some(window) = (unsafe { window.as_mut() }) else {
        return ERR;
    };
    let screen = unsafe { &*window.owner };
    let bounds = if window.physical { screen.grid } else { screen.area };
    if !matches!(window.placement, Placement::Window(..))
        || bounds.subgrid(window.grid.rows as c_int, window.grid.cols as c_int, row, col).is_none()
    {
        return ERR;
    }
    window.placement = Placement::Window(row as usize, col as usize);
    window.touch();
    OK
}

#[no_mangle]
pub unsafe extern "C" fn dupwin(window: *mut Window) -> *mut Window {
    let Some(source) = (unsafe { window.as_ref() }) else {
        return ptr::null_mut();
    };
    let result = Window::allocate(source.grid.packed(), source.placement, source.owner);
    let Some(target) = (unsafe { result.as_mut() }) else {
        return ptr::null_mut();
    };
    for row in 0..source.grid.rows {
        unsafe {
            ptr::copy_nonoverlapping(
                source.cells.add(source.grid.offset(row, 0)),
                target.cells.add(target.grid.offset(row, 0)),
                source.grid.cols,
            );
        }
    }
    target.attributes = source.attributes;
    target.physical = source.physical;
    target.timeout = source.timeout;
    target.keypad = source.keypad;
    target.no_escape_timeout = source.no_escape_timeout;
    target.clear_on_refresh = source.clear_on_refresh;
    target.leave_cursor = source.leave_cursor;
    target.sync_on_change = source.sync_on_change;
    target.immediate = source.immediate;
    target.line_edits = source.line_edits;
    target.char_edits = source.char_edits;
    target.dirty_lines_mut().copy_from_slice(source.dirty_lines());
    result
}

macro_rules! coordinate {
    ($name:ident, |$window:ident| $value:expr) => {
        #[no_mangle]
        pub unsafe extern "C" fn $name(window: *const Window) -> c_int {
            unsafe { window.as_ref() }.map_or(ERR, |$window| $value)
        }
    };
}

coordinate!(getbegy, |win| win.placement.origin().0 as c_int);
coordinate!(getbegx, |win| win.placement.origin().1 as c_int);
coordinate!(getcury, |win| win.grid.row as c_int);
coordinate!(getcurx, |win| win.grid.col as c_int);
coordinate!(getmaxy, |win| win.grid.rows as c_int);
coordinate!(getmaxx, |win| win.grid.cols as c_int);
coordinate!(getpary, |win| if win.parent.is_null() { ERR } else { win.parent_origin.0 as c_int });
coordinate!(getparx, |win| if win.parent.is_null() { ERR } else { win.parent_origin.1 as c_int });

#[no_mangle]
pub unsafe extern "C" fn touchwin(window: *mut Window) -> c_int {
    let Some(window) = (unsafe { window.as_mut() }) else {
        return ERR;
    };
    window.touch();
    OK
}

#[no_mangle]
pub unsafe extern "C" fn touchline(window: *mut Window, start: c_int, count: c_int) -> c_int {
    unsafe { wtouchln(window, start, count, 1) }
}

impl Screen {
    fn mark_redraw(&mut self, row: usize, col: usize, rows: usize, cols: usize) {
        let redraw = unsafe { slice::from_raw_parts_mut(self.redraw, self.grid.storage_len()) };
        for row in row..row + rows {
            let start = self.grid.offset(row, col);
            redraw[start..start + cols].fill(true);
        }
        self.painted = None;
    }
}

#[no_mangle]
pub unsafe extern "C" fn wredrawln(window: *mut Window, start: c_int, count: c_int) -> c_int {
    let (Some(window), Ok(count)) = (unsafe { window.as_mut() }, usize::try_from(count)) else {
        return ERR;
    };
    let start = start.max(0) as usize;
    if start >= window.grid.rows {
        return ERR;
    }
    let end = (start + count).min(window.grid.rows);
    if start == end {
        return OK;
    }
    window.changed(start..end);
    let screen = unsafe { &mut *window.owner };
    match window.placement {
        Placement::Window(row, col) => {
            let top = if window.physical { 0 } else { screen.top };
            screen.mark_redraw(top + row + start, col, end - start, window.grid.cols);
        }
        Placement::Pad(Some(view)) => {
            let first = start.max(view.source.0);
            let last = end.min(view.source.0 + view.rows);
            if first < last {
                let row = screen.top + view.target.0 + first - view.source.0;
                screen.mark_redraw(row, view.target.1, last - first, view.cols);
            }
        }
        Placement::Pad(None) => {}
    }
    OK
}

#[no_mangle]
pub unsafe extern "C" fn redrawwin(window: *mut Window) -> c_int {
    let Some(win) = (unsafe { window.as_ref() }) else {
        return ERR;
    };
    unsafe { wredrawln(window, 0, win.grid.rows as c_int) }
}

#[no_mangle]
pub unsafe extern "C" fn untouchwin(window: *mut Window) -> c_int {
    let Some(window) = (unsafe { window.as_mut() }) else {
        return ERR;
    };
    window.dirty_lines_mut().fill(false);
    OK
}

#[no_mangle]
pub unsafe extern "C" fn wtouchln(
    window: *mut Window, start: c_int, count: c_int, changed: c_int,
) -> c_int {
    let (Some(window), Ok(start), Ok(count)) =
        (unsafe { window.as_mut() }, usize::try_from(start), usize::try_from(count))
    else {
        return ERR;
    };
    if !matches!(changed, 0 | 1) {
        return ERR;
    }
    let Some(lines) = window.dirty_lines_mut().get_mut(start..start + count) else {
        return ERR;
    };
    lines.fill(changed == 1);
    OK
}

#[no_mangle]
pub unsafe extern "C" fn is_linetouched(window: *mut Window, line: c_int) -> bool {
    let (Some(window), Ok(line)) = (unsafe { window.as_ref() }, usize::try_from(line)) else {
        return false;
    };
    window.dirty_lines().get(line).copied().unwrap_or(false)
}

#[no_mangle]
pub unsafe extern "C" fn is_wintouched(window: *mut Window) -> bool {
    unsafe { window.as_ref() }.is_some_and(|window| window.dirty_lines().contains(&true))
}

#[no_mangle]
pub unsafe extern "C" fn syncok(window: *mut Window, enabled: bool) -> c_int {
    let Some(window) = (unsafe { window.as_mut() }) else {
        return ERR;
    };
    window.sync_on_change = enabled;
    OK
}

#[no_mangle]
pub unsafe extern "C" fn wsyncup(window: *mut Window) {
    if let Some(window) = unsafe { window.as_ref() } {
        window.sync_up();
    }
}

#[no_mangle]
pub unsafe extern "C" fn wsyncdown(window: *mut Window) {
    if let Some(window) = unsafe { window.as_mut() } {
        window.sync_down();
    }
}

#[no_mangle]
pub unsafe extern "C" fn wcursyncup(window: *mut Window) {
    let Some(window) = (unsafe { window.as_ref() }) else {
        return;
    };
    let (mut row, mut col) = (window.grid.row, window.grid.col);
    let (mut ancestor, mut origin) = (window.parent, window.parent_origin);
    while let Some(window) = unsafe { ancestor.as_mut() } {
        row += origin.0;
        col += origin.1;
        window.grid.move_to(row, col);
        (ancestor, origin) = (window.parent, window.parent_origin);
    }
}
