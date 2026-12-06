use dcpu32_win_user::pmwin::{
    ClassInfo, CreateWindow, Paint, RectL, Thread, WindowParams, HWND_DESKTOP, QW_OWNER, WM_CHAR,
    WM_CREATE, WM_DESTROY, WM_ENABLE, WM_PAINT, WM_QUERYDLGCODE, WM_QUERYWINDOWPARAMS,
    WM_SETWINDOWPARAMS, WM_SHOW, WM_TIMER, WPM_CBCTLDATA, WPM_CCHTEXT, WPM_CTLDATA, WPM_PRESPARAMS, WPM_TEXT,
};

use super::{
    alloc::boxed::Box, begin_paint, enable_window, end_paint, invalidate_rect, is_window_enabled,
    query_capture, query_sys_value, query_window, query_window_rect, query_window_ulong,
    query_window_ushort, set_capture, WINDOWS,
};
use super::super::{device_rect, post_window, start_timer, stop_timer};

pub(super) const WM_VSCROLL: u32 = 0x31;
pub(super) const WM_HSCROLL: u32 = 0x32;
const WM_MOUSEMOVE: u32 = 0x70;
const WM_BUTTON1DOWN: u32 = 0x71;
const WM_BUTTON1UP: u32 = 0x72;
const WM_BUTTON1DBLCLK: u32 = 0x73;
const SBM_SETSCROLLBAR: u32 = 0x1a0;
const SBM_SETPOS: u32 = 0x1a1;
const SBM_QUERYPOS: u32 = 0x1a2;
const SBM_QUERYRANGE: u32 = 0x1a3;
const SBM_SETTHUMBSIZE: u32 = 0x1a6;
const SB_LINE_BACK: u16 = 1;
const SB_LINE_FORWARD: u16 = 2;
const SB_PAGE_BACK: u16 = 3;
const SB_PAGE_FORWARD: u16 = 4;
const SB_SLIDERTRACK: u16 = 5;
const SB_SLIDERPOSITION: u16 = 6;
const SB_ENDSCROLL: u16 = 7;
const SBS_VERT: u32 = 1;
const SBS_THUMBSIZE: u32 = 2;
const SBS_AUTOTRACK: u32 = 4;
const TID_SCROLL: u16 = 10;

pub(super) const CLASS: ClassInfo = ClassInfo { proc: Some(procedure), style: 4, window_data: 0 };

pub(super) const fn control_bytes(style: u32) -> usize {
    if style & SBS_THUMBSIZE == 0 { 10 } else { 14 }
}

#[derive(Clone, Copy)]
enum Press {
    Repeat { command: u16, point: usize, first: bool },
    Drag { grab: i32, axis: i32, position: i32 },
}

#[derive(Clone, Copy)]
pub(super) struct ScrollBar {
    first: i32,
    last: i32,
    position: i32,
    thumb: Option<(i32, i32)>,
    press: Option<Press>,
}

impl ScrollBar {
    fn set_range(&mut self, first: i32, last: i32, position: i32) {
        self.first = first.max(0);
        self.last = last.max(self.first);
        self.position = position.clamp(self.first, self.last);
    }

    fn set_thumb(&mut self, visible: i32, total: i32) -> bool {
        let total = total.max(0);
        let visible = visible.clamp(0, total);
        self.thumb = Some((visible, total));
        visible < total
    }

    // Both callers check the buffer length before reading the fixed fields.
    unsafe fn apply_control_data(&mut self, data: *const u8, extended: bool) -> Option<bool> {
        let [_, _, first, last, position] = unsafe { data.cast::<[i16; 5]>().read_unaligned() };
        self.set_range(first.into(), last.into(), position.into());
        extended.then(|| {
            let [visible, total] = unsafe { data.add(10).cast::<[i16; 2]>().read_unaligned() };
            self.set_thumb(visible.into(), total.into())
        })
    }

    fn control_data(self, size: usize) -> [[u8; 2]; 7] {
        let (visible, total) = self.thumb.unwrap_or_default();
        [size as i16, 0, self.first as i16, self.last as i16, self.position as i16, visible as i16, total as i16]
            .map(i16::to_le_bytes)
    }
}

fn with_bar<T>(hwnd: u32, action: impl FnOnce(&mut ScrollBar) -> T) -> Option<T> {
    WINDOWS.with_table(|table| {
        let window = table.procedures.iter_mut().flatten().find(|window| window.hwnd == hwnd)?;
        Some(action(window.scrollbar.as_mut()?))
    }).flatten()
}

fn initialize(thread: &mut Thread<'_>, hwnd: u32, create: &CreateWindow, data: usize) -> bool {
    let mut bar = ScrollBar { first: 0, last: 100, position: 0, thumb: None, press: None };
    let mut enabled = true;
    if data != 0 {
        if usize::from(unsafe { (data as *const u16).read_unaligned() }) < control_bytes(create.style) {
            return false;
        }
        enabled = unsafe { bar.apply_control_data(data as *const u8, create.style & SBS_THUMBSIZE != 0) }
            .unwrap_or(true);
    }
    let installed = WINDOWS.with_table(|table| {
        let Some(window) = table.procedures.iter_mut().flatten().find(|window| window.hwnd == hwnd)
        else { return false; };
        window.scrollbar = Some(bar);
        true
    }).unwrap_or(false);
    if installed && !enabled { enable_window(thread, hwnd, 0); }
    installed
}

fn query_params(thread: &Thread<'_>, hwnd: u32, params: &mut WindowParams) -> bool {
    let Some(bar) = with_bar(hwnd, |bar| *bar) else { return false; };
    let size = control_bytes(query_window_ulong(thread, hwnd, -2));
    if params.status & (WPM_CCHTEXT | WPM_TEXT) != 0 { params.text_length = 0; }
    if params.status & WPM_TEXT != 0 { return false; }
    if params.status & WPM_CTLDATA != 0 {
        let count = size.min(usize::from(params.control_bytes));
        if count != 0 {
            if params.control.is_null() { return false; }
            let bytes = bar.control_data(size);
            unsafe { core::ptr::copy_nonoverlapping(bytes.as_flattened().as_ptr(), params.control.cast(), count); }
        }
        params.control_bytes = count as u16;
    }
    if params.status & WPM_CBCTLDATA != 0 { params.control_bytes = size as u16; }
    params.presentation_bytes = 0;
    params.status & WPM_PRESPARAMS == 0
}

fn set_params(thread: &mut Thread<'_>, hwnd: u32, params: &WindowParams) -> bool {
    if params.status & WPM_CTLDATA == 0 || params.control.is_null() || params.control_bytes < 10 {
        return false;
    }
    let style = query_window_ulong(thread, hwnd, -2);
    let length = usize::from(params.control_bytes);
    let declared = usize::from(unsafe { params.control.cast::<u16>().read_unaligned() });
    if !(10..=length).contains(&declared) { return false; }
    let extended = style & SBS_THUMBSIZE != 0 && declared >= control_bytes(style);
    let Some(enabled) = with_bar(hwnd, |bar| unsafe { bar.apply_control_data(params.control.cast(), extended) })
    else { return false; };
    if let Some(enabled) = enabled { enable_window(thread, hwnd, u32::from(enabled)); }
    repaint(thread, hwnd);
    true
}

struct Layout {
    vertical: bool,
    length: i32,
    cross: i32,
    arrow: i32,
    slider: i32,
    extent: i32,
}

impl Layout {
    fn new(bounds: RectL, style: u32, bar: ScrollBar) -> Self {
        let vertical = style & SBS_VERT != 0;
        let (length, cross) = if vertical { (bounds.top, bounds.right) } else { (bounds.right, bounds.top) };
        let length = length.max(0);
        let cross = cross.max(0);
        let arrow = cross.min(length / 2);
        let track = length - 2 * arrow;
        let extent = match bar.thumb {
            Some((visible, total)) if total > 0 => proportional(track, visible, total).max(arrow).min(track),
            _ => arrow.min(track),
        };
        let slider = arrow + proportional(track - extent, bar.position - bar.first, bar.last - bar.first);
        Self { vertical, length, cross, arrow, slider, extent }
    }

    fn rect(&self, start: i32, end: i32, a: i32, b: i32) -> RectL {
        if self.vertical { RectL::new(a, self.length - end, b, self.length - start) }
        else { RectL::new(start, a, end, b) }
    }

    fn point(&self, packed: usize) -> (i32, bool) {
        let x = i32::from(packed as i16);
        let y = i32::from((packed >> 16) as i16);
        let (axis, cross) = if self.vertical { (self.length - 1 - y, x) } else { (x, y) };
        (axis, (0..self.length).contains(&axis) && (0..self.cross).contains(&cross))
    }

    fn command(&self, axis: i32) -> u16 {
        if axis < self.arrow { SB_LINE_BACK }
        else if axis >= self.length - self.arrow { SB_LINE_FORWARD }
        else if axis < self.slider { SB_PAGE_BACK }
        else if axis >= self.slider + self.extent { SB_PAGE_FORWARD }
        else { SB_SLIDERTRACK }
    }
}

fn proportional(length: i32, part: i32, total: i32) -> i32 {
    if total == 0 { 0 } else { (i64::from(length) * i64::from(part) / i64::from(total)) as i32 }
}

fn notify(thread: &mut Thread<'_>, hwnd: u32, style: u32, command: u16, position: i32) {
    let owner = query_window(thread, hwnd, QW_OWNER, 0);
    if owner == 0 || owner == hwnd { return; }
    let message = if style & SBS_VERT != 0 { WM_VSCROLL } else { WM_HSCROLL };
    let id = u32::from(query_window_ushort(thread, hwnd, -1));
    post_window(thread, owner, message as u16, id, u32::from(position as u16) | (u32::from(command) << 16));
}

fn repaint(thread: &Thread<'_>, hwnd: u32) {
    invalidate_rect(thread, hwnd, None, 0);
}

fn clear_press(thread: &Thread<'_>, hwnd: u32) -> Option<Press> {
    let press = with_bar(hwnd, |bar| bar.press.take()).flatten()?;
    if matches!(press, Press::Repeat { .. }) { stop_timer(thread, thread.anchor(), hwnd, TID_SCROLL); }
    if query_capture(thread, HWND_DESKTOP, 0) == hwnd { set_capture(thread, HWND_DESKTOP, 0); }
    repaint(thread, hwnd);
    Some(press)
}

fn interact(thread: &mut Thread<'_>, hwnd: u32, message: u32, point: usize) -> usize {
    let Some(bar) = with_bar(hwnd, |bar| *bar) else { return 0; };
    let style = query_window_ulong(thread, hwnd, -2);
    let mut bounds = RectL::EMPTY;
    if query_window_rect(thread, hwnd, Some(&mut bounds)) == 0 { return 0; }
    let layout = Layout::new(bounds, style, bar);
    let (axis, inside) = layout.point(point);
    match message {
        WM_BUTTON1DOWN | WM_BUTTON1DBLCLK => {
            if !inside || bar.press.is_some() || is_window_enabled(thread, hwnd) == 0
                || set_capture(thread, HWND_DESKTOP, hwnd) == 0
            {
                return 0;
            }
            let command = layout.command(axis);
            let press = if command == SB_SLIDERTRACK {
                Press::Drag { grab: axis - layout.slider, axis, position: bar.position }
            } else {
                let delay = query_sys_value(HWND_DESKTOP, 10).max(1) as u32;
                start_timer(thread, thread.anchor(), hwnd, TID_SCROLL, delay);
                Press::Repeat { command, point, first: true }
            };
            with_bar(hwnd, |bar| bar.press = Some(press));
            if command != SB_SLIDERTRACK { notify(thread, hwnd, style, command, 0); }
            repaint(thread, hwnd);
        }
        _ => {
            let Some(press) = bar.press else { return 0; };
            if query_capture(thread, HWND_DESKTOP, 0) != hwnd {
                clear_press(thread, hwnd);
                return 0;
            }
            match press {
                Press::Repeat { command, point: previous, first } => match message {
                    WM_BUTTON1UP => {
                        clear_press(thread, hwnd);
                        notify(thread, hwnd, style, SB_ENDSCROLL, i32::from(inside));
                    }
                    WM_TIMER => {
                        if first {
                            let period = query_sys_value(HWND_DESKTOP, 11).max(1) as u32;
                            start_timer(thread, thread.anchor(), hwnd, TID_SCROLL, period);
                            with_bar(hwnd, |bar| bar.press = Some(Press::Repeat { command, point: previous, first: false }));
                        }
                        let (axis, inside) = layout.point(previous);
                        if inside && layout.command(axis) == command { notify(thread, hwnd, style, command, 0); }
                    }
                    _ => {
                        with_bar(hwnd, |bar| bar.press = Some(Press::Repeat { command, point, first }));
                        let (old_axis, old_inside) = layout.point(previous);
                        if inside != old_inside || layout.command(axis) != layout.command(old_axis) {
                            repaint(thread, hwnd);
                        }
                    }
                },
                Press::Drag { grab, axis: old_axis, position: previous } if message != WM_TIMER => {
                    let travel = layout.length - 2 * layout.arrow - layout.extent;
                    let position = if travel == 0 || axis == old_axis { previous.clamp(bar.first, bar.last) } else {
                        bar.first + proportional(bar.last - bar.first, (axis - grab - layout.arrow).clamp(0, travel), travel)
                    };
                    if message == WM_BUTTON1UP { clear_press(thread, hwnd); }
                    else if position == previous { return 0; }
                    with_bar(hwnd, |bar| {
                        if style & SBS_AUTOTRACK != 0 { bar.position = position; }
                        if message != WM_BUTTON1UP { bar.press = Some(Press::Drag { grab, axis, position }); }
                    });
                    if style & SBS_AUTOTRACK != 0 { repaint(thread, hwnd); }
                    notify(thread, hwnd, style,
                        if message == WM_BUTTON1UP { SB_SLIDERPOSITION } else { SB_SLIDERTRACK }, position);
                }
                _ => {}
            }
        }
    }
    0
}

#[inline(never)]
fn paint(thread: &Thread<'_>, hwnd: u32) {
    let Some(bar) = with_bar(hwnd, |bar| *bar) else { return; };
    let style = query_window_ulong(thread, hwnd, -2);
    let enabled = is_window_enabled(thread, hwnd) != 0;
    let mut bounds = RectL::EMPTY;
    if query_window_rect(thread, hwnd, Some(&mut bounds)) == 0 { return; }
    let layout = Layout::new(bounds, style, bar);
    let mut slot = Box::write(Box::new_uninit(), dcpu32_gpi::device::CachedWindowPs::default());
    let mut paint = Paint::cached(&mut slot);
    if begin_paint(thread, hwnd, &mut paint, None) == 0 { return; }
    if let Some(ps) = paint.try_presentation_space() {
        if let Some(colors) = super::system_colors() { ps.set_system_colors(colors); }
        let mut fill = |rect, color| { let _ = ps.fill_device_rectangle(device_rect(rect), color); };
        fill(bounds, -25);
        let pressed = match bar.press {
            Some(Press::Repeat { command, point, .. }) if layout.point(point).1
                && layout.command(layout.point(point).0) == command => command,
            _ => 0,
        };
        for (start, end, command) in [
            (0, layout.arrow, SB_LINE_BACK),
            (layout.length - layout.arrow, layout.length, SB_LINE_FORWARD),
            (layout.slider, layout.slider + layout.extent, SB_SLIDERTRACK),
        ] {
            if start == end { continue; }
            fill(layout.rect(start, end, 0, layout.cross), -19);
            if end - start > 2 && layout.cross > 2 {
                fill(layout.rect(start + 1, end - 1, 1, layout.cross - 1),
                    if pressed == command { -24 } else { -20 });
            }
            if command == SB_SLIDERTRACK { continue; }
            let center = (start + end) / 2;
            let middle = layout.cross / 2;
            let radius = (layout.arrow.min(layout.cross) / 4).min(4);
            for step in 0..radius {
                let axis = if command == SB_LINE_BACK { center - radius / 2 + step } else { center + radius / 2 - step };
                fill(layout.rect(axis, axis + 1, middle - step, middle + step + 1),
                    if enabled { -19 } else { -24 });
            }
        }
    }
    end_paint(thread, &mut paint);
}

pub(in crate::pmwin_abi) extern "C" fn procedure(
    thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize,
) -> usize {
    match message {
        WM_CREATE => {
            let Some(create) = (unsafe { (second as *const CreateWindow).as_ref() }) else { return 1; };
            usize::from(!initialize(thread, hwnd, create, first))
        }
        WM_DESTROY => { clear_press(thread, hwnd); 0 }
        WM_ENABLE | WM_SHOW => {
            if first == 0 { clear_press(thread, hwnd); }
            repaint(thread, hwnd);
            0
        }
        WM_PAINT => { paint(thread, hwnd); 0 }
        WM_QUERYDLGCODE => 0x80,
        WM_QUERYWINDOWPARAMS => {
            let Some(params) = (unsafe { (first as *mut WindowParams).as_mut() }) else { return 0; };
            usize::from(query_params(thread, hwnd, params))
        }
        WM_SETWINDOWPARAMS => {
            let Some(params) = (unsafe { (first as *const WindowParams).as_ref() }) else { return 0; };
            usize::from(set_params(thread, hwnd, params))
        }
        WM_MOUSEMOVE => {
            super::pointer::set_for_window(thread, hwnd, dcpu32_win_user::pmwin::SPTR_ARROW);
            interact(thread, hwnd, message, first)
        }
        WM_BUTTON1DOWN | WM_BUTTON1UP | WM_BUTTON1DBLCLK => interact(thread, hwnd, message, first),
        WM_TIMER if first as u16 == TID_SCROLL => interact(thread, hwnd, message, 0),
        SBM_QUERYPOS => with_bar(hwnd, |bar| bar.position as usize).unwrap_or(0),
        SBM_QUERYRANGE => with_bar(hwnd, |bar| bar.first as usize | ((bar.last as usize) << 16)).unwrap_or(0),
        SBM_SETPOS | SBM_SETSCROLLBAR => {
            let applied = with_bar(hwnd, |bar| {
                let position = i32::from(first as i16);
                if message == SBM_SETSCROLLBAR {
                    bar.set_range(i32::from(second as i16), i32::from((second >> 16) as i16), position);
                } else {
                    bar.position = position.clamp(bar.first, bar.last);
                }
            }).is_some();
            if applied { repaint(thread, hwnd); }
            usize::from(applied)
        }
        SBM_SETTHUMBSIZE => {
            let Some(enabled) = with_bar(hwnd, |bar| bar.set_thumb(first as i16 as i32, (first >> 16) as i16 as i32))
            else { return 0; };
            enable_window(thread, hwnd, u32::from(enabled));
            repaint(thread, hwnd);
            1
        }
        WM_CHAR if first & 0x72 == 2 && is_window_enabled(thread, hwnd) != 0 => {
            let style = query_window_ulong(thread, hwnd, -2);
            let command = match (second >> 16) as u16 {
                0x15 | 0x16 => SB_LINE_BACK,
                0x17 | 0x18 => SB_LINE_FORWARD,
                0x11 => SB_PAGE_BACK,
                0x12 => SB_PAGE_FORWARD,
                _ => return super::dialog::forward_character(thread, hwnd, first, second),
            };
            notify(thread, hwnd, style, command, 0);
            1
        }
        _ => super::def_window_proc(thread, hwnd, message, first, second),
    }
}
