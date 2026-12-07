use dcpu32_gpi::{bitmap::{Bitmap, BitmapResource}, Gpi, Point, Rect};
use dcpu32_win_user::pmwin::{ButtonControlData, ClassInfo, CreateWindow, Paint, PointerImage, PointerResource,
    RectL, Thread, UserButton, WindowPos, DP_HALFTONED, DT_CENTER, DT_MNEMONIC,
    DT_VCENTER, SWP_NOADJUST, SWP_SIZE,
    HWND_DESKTOP, QW_NEXT, QW_OWNER, QW_PARENT, WINDOW_CAPACITY, WM_CHAR, WM_COMMAND, WM_CREATE,
    WM_ENABLE, WM_HELP, WM_MATCHMNEMONIC, WM_PAINT, WM_QUERYDLGCODE, WM_SYSCOMMAND, WS_TABSTOP};

use super::{alloc::boxed::Box, control_bitmap::ControlBitmap, dialog, enum_dialog_item, invalidate_rect,
    is_window_enabled, pointer, query_capture, query_sys_value, query_window,
    query_window_rect, query_window_ulong, query_window_ushort, set_capture, set_focus,
    set_window_bits, set_window_pos, set_window_ulong, with_title, WINDOWS};

pub(super) const BM_CLICK: u32 = 0x0120;
const BM_QUERYCHECKINDEX: u32 = 0x0121;
const BM_QUERYHILITE: u32 = 0x0122;
const BM_SETHILITE: u32 = 0x0123;
const BM_QUERYCHECK: u32 = 0x0124;
const BM_SETCHECK: u32 = 0x0125;
const BM_SETDEFAULT: u32 = 0x0126;
const BM_AUTOSIZE: u32 = 0x0128;
const WM_CONTROL: u16 = 0x0030;
const WM_BUTTON1DOWN: u32 = 0x0071;
const WM_BUTTON1UP: u32 = 0x0072;
const WM_BUTTON1DBLCLK: u32 = 0x0073;
const BS_TEXT: u32 = 0x10;
const BS_MINIICON: u32 = 0x20;
const BS_BITMAP: u32 = 0x40;
const BS_ICON: u32 = 0x80;
const IMAGE_STYLES: u32 = BS_MINIICON | BS_BITMAP | BS_ICON;
pub(super) const BS_HELP: u32 = 0x0100;
const BS_SYSCOMMAND: u32 = 0x0200;
pub(super) const BS_DEFAULT: u32 = 0x0400;
const BS_NOPOINTERFOCUS: u32 = 0x0800;
const BS_NOBORDER: u32 = 0x1000;
const BS_NOCURSORSELECT: u32 = 0x2000;
const BS_AUTOSIZE: u32 = 0x4000;
const PUSH: u32 = 0;
const CHECK: u32 = 1;
const AUTO_CHECK: u32 = 2;
const RADIO: u32 = 3;
const AUTO_RADIO: u32 = 4;
const THREE_STATE: u32 = 5;
const AUTO_THREE_STATE: u32 = 6;
const USER: u32 = 7;
const NOTEBOOK: u32 = 8;
const MARK_SIZE: i32 = 14;
const MARK_GAP: i32 = 4;
pub(super) const CONTROL_DATA_BYTES: usize = core::mem::size_of::<ButtonControlData>();
const BN_PAINT: u32 = 3;
const BDS_HILITED: u32 = 0x0100;
const BDS_DISABLED: u32 = 0x0200;
const BDS_DEFAULT: u32 = 0x0400;

pub(super) const CLASS: ClassInfo = ClassInfo { proc: Some(procedure), style: 0, window_data: 0 };

#[derive(Clone, Copy, Default)]
pub(super) struct State {
    check: u16,
    highlighted: bool,
    last_drawn: Option<u32>,
    drawing: bool,
}

pub(super) enum Image {
    Bitmap(ControlBitmap),
    Icon(Box<PointerImage>),
}

fn image_style(style: u32) -> bool {
    push_button(primary(style)) && style & IMAGE_STYLES != 0
}

unsafe fn image_from_handle(style: u32, handle: u32) -> Option<Image> {
    if handle == 0 || !image_style(style) { return None; }
    if style & BS_BITMAP != 0 {
        let bitmap = handle as usize as *const Bitmap<'_>;
        if !bitmap.is_aligned() { return None; }
        // The native caller lends a GPI bitmap while creating the control.
        ControlBitmap::from_bitmap(unsafe { &*bitmap }).map(Image::Bitmap)
    } else {
        pointer::query(handle).map(|image| Image::Icon(Box::new(image)))
    }
}

fn resource_label(title: &[u8]) -> Option<(u16, &[u8])> {
    let title = title.strip_prefix(b"#")?;
    let (number, rest) = title.split_at(title.iter().position(|&byte| byte == b'\t').unwrap_or(title.len()));
    let caption = rest.get(1..).unwrap_or_default();
    if number.is_empty() || !number.iter().all(u8::is_ascii_digit) { return None; }
    let id = core::str::from_utf8(number).ok()?.parse().ok()?;
    Some((id, caption))
}

fn store_image(hwnd: u32, image: Image) {
    WINDOWS.with_table(|table| {
        if let Some(entry) = table.procedures.iter_mut().flatten().find(|entry| entry.hwnd == hwnd) {
            entry.button_image = Some(image);
        }
    });
}

pub(super) fn set_resource_image(hwnd: u32, style: u32, module: &[u8]) {
    if !image_style(style) { return; }
    let Some(id) = with_title(hwnd, |text| resource_label(text).map(|(id, _)| id)).flatten() else { return; };
    let image = if style & BS_BITMAP != 0 {
        BitmapResource::from_module(module, id).ok().flatten().and_then(ControlBitmap::copy).map(Image::Bitmap)
    } else {
        let size = Point::new(query_sys_value(HWND_DESKTOP, 38), query_sys_value(HWND_DESKTOP, 39));
        PointerResource::from_module(module, id).and_then(|resource| resource.image(size))
            .map(|image| Image::Icon(Box::new(image)))
    };
    if let Some(image) = image {
        store_image(hwnd, image);
    }
}

pub(super) fn auto_size_dimensions(style: u32, width: i32, height: i32) -> bool {
    style & BS_AUTOSIZE != 0 && width >= -1 && height >= -1
}

fn push_button(kind: u32) -> bool { matches!(kind, PUSH | NOTEBOOK) }

fn caption(style: u32, text: &[u8]) -> &[u8] {
    if !image_style(style) { text }
    else if style & BS_TEXT == 0 { &[] }
    else { resource_label(text).map_or(text, |(_, caption)| caption) }
}

fn border_width(style: u32) -> i32 {
    if style & BS_NOBORDER != 0 { 0 }
    else if style & BS_DEFAULT != 0 { 2 }
    else { 1 }
}

#[inline(never)]
pub(super) fn preferred_size(hwnd: u32, style: u32) -> Option<Point> {
    WINDOWS.with_table(|table| {
        let entry = table.procedures.iter().flatten().find(|entry| entry.hwnd == hwnd)?;
        let text = caption(style, entry.title.as_deref().unwrap_or_default());
        let label = super::super::draw_text::button_label_size(text);
        let picture = entry.button_image.as_ref().filter(|_| image_style(style)).and_then(|image| image.size(style));
        let mut width = label.x;
        let mut height = label.y;
        if let Some(image) = picture {
            width = width.max(image.x);
            height += image.y;
        }
        if matches!(primary(style), CHECK..=AUTO_THREE_STATE) {
            width += MARK_SIZE + MARK_GAP;
            height = height.max(MARK_SIZE);
        }
        let border = 2 * border_width(style);
        Some(Point::new((width + 8 + border).min(i32::from(i16::MAX)),
            (height + 4 + border).min(i32::from(i16::MAX))))
    }).flatten()
}

fn state<T>(hwnd: u32, action: impl FnOnce(&mut Option<State>) -> T) -> Option<T> {
    WINDOWS.with_table(|table| {
        let entry = table.procedures.iter_mut().flatten().find(|entry| entry.hwnd == hwnd)?;
        Some(action(&mut entry.button))
    }).flatten()
}

fn style(thread: &Thread<'_>, hwnd: u32) -> u32 {
    query_window_ulong(thread, hwnd, -2)
}

fn primary(style: u32) -> u32 { style & 0x0f }

pub(super) fn auto_radio_cursor_select(thread: &Thread<'_>, hwnd: u32) -> bool {
    let flags = style(thread, hwnd);
    primary(flags) == AUTO_RADIO && flags & BS_NOCURSORSELECT == 0
}

fn check_limit(kind: u32) -> u16 {
    match kind {
        CHECK..=AUTO_RADIO => 1,
        THREE_STATE | AUTO_THREE_STATE | USER => 2,
        _ => 0,
    }
}

fn set_radio_tabstop(thread: &Thread<'_>, hwnd: u32, checked: bool) {
    set_window_bits(thread, hwnd, -2, if checked { WS_TABSTOP } else { 0 }, WS_TABSTOP);
}

fn redraw(thread: &mut Thread<'_>, hwnd: u32) {
    invalidate_rect(thread, hwnd, None, 0);
    update_user_button(thread, hwnd);
}

fn update_user_button(thread: &mut Thread<'_>, hwnd: u32) {
    if primary(style(thread, hwnd)) == USER
        && state(hwnd, |record| record.is_some_and(|button| !button.drawing)) == Some(true)
    {
        super::update_window(thread, hwnd);
    }
}

fn set_check(thread: &Thread<'_>, hwnd: u32, value: u16, radio: bool) -> usize {
    let previous = state(hwnd, |record| record.as_mut().map(|state| core::mem::replace(&mut state.check, value))).flatten();
    if radio && previous.is_some() {
        set_radio_tabstop(thread, hwnd, value != 0);
    }
    if previous.is_some_and(|previous| previous != value) {
        invalidate_rect(thread, hwnd, None, 0);
    }
    usize::from(previous.unwrap_or_default())
}

fn set_hilite(thread: &mut Thread<'_>, hwnd: u32, highlighted: bool) -> usize {
    let previous = state(hwnd, |record| record.as_mut().map(|state| {
        core::mem::replace(&mut state.highlighted, highlighted)
    })).flatten();
    if previous.is_some_and(|previous| previous != highlighted) {
        redraw(thread, hwnd);
    }
    usize::from(previous.unwrap_or_default())
}

fn radio_group<'a, 'b>(thread: &'a Thread<'b>, hwnd: u32) -> impl Iterator<Item = u32> + use<'a, 'b> {
    let parent = query_window(thread, hwnd, QW_PARENT, 0);
    let mut next = enum_dialog_item(thread, parent, hwnd, 4, 0);
    let last = enum_dialog_item(thread, parent, hwnd, 5, 0);
    core::iter::from_fn(move || {
        if next == 0 { return None; }
        let window = next;
        next = if window == last { 0 } else { query_window(thread, window, QW_NEXT, 0) };
        Some(window)
    }).take(WINDOW_CAPACITY).filter(move |&window| {
        state(window, |record| record.is_some()) == Some(true)
            && matches!(primary(style(thread, window)), RADIO | AUTO_RADIO)
    })
}

fn activate(thread: &mut Thread<'_>, hwnd: u32, style: u32, mouse: bool, double: bool) {
    if is_window_enabled(thread, hwnd) == 0 { return; }
    let kind = primary(style);
    match kind {
        AUTO_CHECK | AUTO_THREE_STATE => {
            let check = state(hwnd, |record| record.unwrap_or_default().check).unwrap_or_default();
            set_check(thread, hwnd, (check + 1) % if kind == AUTO_CHECK { 2 } else { 3 }, false);
        }
        AUTO_RADIO => {
            for window in radio_group(thread, hwnd) {
                set_check(thread, window, u16::from(window == hwnd), true);
            }
        }
        _ => {}
    }
    let owner = query_window(thread, hwnd, QW_OWNER, 0);
    if owner == 0 { return; }
    let id = u32::from(query_window_ushort(thread, hwnd, -1));
    let message = if style & BS_HELP != 0 { WM_HELP }
        else if style & BS_SYSCOMMAND != 0 && push_button(kind) { WM_SYSCOMMAND }
        else if push_button(kind) { WM_COMMAND } else { 0 };
    if message != 0 {
        let source = 1 | (u32::from(mouse) << 16);
        super::super::post_window(thread, owner, message as u16, id, source);
    } else {
        let notification = if double { 2 } else { 1 };
        super::super::send_window(thread, owner, WM_CONTROL, (id | (notification << 16)) as usize, hwnd as usize);
    }
}

pub(in crate::pmwin_abi) extern "C" fn procedure(
    thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize,
) -> usize {
    match message {
        WM_CREATE => {
            if state(hwnd, |record| record.is_none()) != Some(true) { return 1; }
            let Some(create) = (unsafe { (second as *const CreateWindow).as_ref() }) else { return 1; };
            let kind = primary(create.style);
            let mut initial = State::default();
            let mut image_handle = 0;
            if first != 0 {
                let control = first as *const ButtonControlData;
                // The caller supplies live control data. Dialog resources are checked before this call.
                let size = unsafe { control.cast::<u16>().read_unaligned() };
                if usize::from(size) != CONTROL_DATA_BYTES { return 1; }
                let control = unsafe { control.read_unaligned() };
                let check = control.check_state;
                if check <= check_limit(kind) { initial.check = check; }
                initial.highlighted = control.highlight_state != 0;
                image_handle = control.image;
            }
            if dialog::control_text(thread, hwnd, message, first, second) != 0 { return 1; }
            state(hwnd, |record| *record = Some(initial));
            if let Some(image) = unsafe { image_from_handle(create.style, image_handle) } {
                store_image(hwnd, image);
            }
            if first != 0 && matches!(kind, RADIO | AUTO_RADIO) {
                set_radio_tabstop(thread, hwnd, initial.check != 0);
            }
            0
        }
        BM_CLICK => { activate(thread, hwnd, style(thread, hwnd), false, false); 0 }
        BM_QUERYCHECKINDEX => {
            if !matches!(primary(style(thread, hwnd)), RADIO | AUTO_RADIO) { return u32::MAX as usize; }
            radio_group(thread, hwnd).position(|window| {
                state(window, |record| record.is_some_and(|state| state.check != 0)) == Some(true)
            }).unwrap_or(u32::MAX as usize)
        }
        BM_QUERYHILITE => state(hwnd, |record| usize::from(record.unwrap_or_default().highlighted)).unwrap_or_default(),
        BM_SETHILITE => set_hilite(thread, hwnd, first as u16 != 0),
        BM_QUERYCHECK => state(hwnd, |record| usize::from(record.unwrap_or_default().check)).unwrap_or_default(),
        BM_SETCHECK => {
            let kind = primary(style(thread, hwnd));
            let limit = check_limit(kind);
            let value = first as u16;
            if limit != 0 && value <= limit {
                let old = set_check(thread, hwnd, value, matches!(kind, RADIO | AUTO_RADIO));
                if old != usize::from(value) { update_user_button(thread, hwnd); }
                old
            }
            else { state(hwnd, |record| usize::from(record.unwrap_or_default().check)).unwrap_or_default() }
        }
        BM_SETDEFAULT => {
            let style = style(thread, hwnd);
            if !push_button(primary(style)) && primary(style) != USER { return 0; }
            let value = (style & !BS_DEFAULT) | if first as u16 != 0 { BS_DEFAULT } else { 0 };
            if value != style {
                set_window_ulong(thread, hwnd, -2, value);
                redraw(thread, hwnd);
            }
            1
        }
        BM_AUTOSIZE => {
            let style = style(thread, hwnd);
            if primary(style) != NOTEBOOK { return 0; }
            let Some(size) = preferred_size(hwnd, style) else { return 0; };
            set_window_pos(thread, &WindowPos {
                flags: SWP_SIZE | SWP_NOADJUST, window: hwnd, width: size.x, height: size.y,
                ..WindowPos::default()
            }) as usize
        }
        WM_QUERYDLGCODE => {
            let style = style(thread, hwnd);
            2 | match primary(style) {
                RADIO | AUTO_RADIO => 0x0004,
                CHECK | AUTO_CHECK | THREE_STATE | AUTO_THREE_STATE => 0x0040,
                _ if style & BS_DEFAULT != 0 => 0x0010,
                _ => 0x0020,
            }
        }
        WM_MATCHMNEMONIC => {
            let style = style(thread, hwnd);
            with_title(hwnd, |text| {
                usize::from(super::super::draw_text::mnemonic_matches(caption(style, text), first as u16))
            }).unwrap_or(0)
        }
        WM_BUTTON1DOWN => {
            if is_window_enabled(thread, hwnd) != 0 {
                let flags = style(thread, hwnd);
                if flags & BS_NOPOINTERFOCUS == 0 { set_focus(thread, HWND_DESKTOP, hwnd); }
                if thread.window_proc(hwnd).is_some() {
                    set_capture(thread, HWND_DESKTOP, hwnd);
                    set_hilite(thread, hwnd, true);
                }
            }
            0
        }
        WM_BUTTON1UP | WM_BUTTON1DBLCLK => {
            let held = query_capture(thread, HWND_DESKTOP, 0) == hwnd;
            if held { set_capture(thread, HWND_DESKTOP, 0); }
            set_hilite(thread, hwnd, false);
            let inside = thread.window_position(hwnd).is_some_and(|pos| {
                let x = i32::from(first as i16);
                let y = i32::from((first >> 16) as i16);
                x >= 0 && y >= 0 && x < pos.width && y < pos.height
            });
            if !held || inside {
                activate(thread, hwnd, style(thread, hwnd), true, message == WM_BUTTON1DBLCLK);
            }
            0
        }
        WM_CHAR if second as u16 == u16::from(b' ') && is_window_enabled(thread, hwnd) != 0 => {
            let release = first & 0x0040 != 0;
            set_hilite(thread, hwnd, !release);
            if release { activate(thread, hwnd, style(thread, hwnd), false, false); }
            0
        }
        WM_CHAR => dialog::forward_character(thread, hwnd, first, second),
        WM_ENABLE => { redraw(thread, hwnd); 0 }
        WM_PAINT => paint_button(thread, hwnd),
        _ => dialog::control_text(thread, hwnd, message, first, second),
    }
}

fn paint_button(thread: &mut Thread<'_>, hwnd: u32) -> usize {
    let style = style(thread, hwnd);
    let button = state(hwnd, |record| record.unwrap_or_default()).unwrap_or_default();
    if button.drawing { return 0; }
    let mut bounds = RectL::EMPTY;
    if query_window_rect(thread, hwnd, Some(&mut bounds)) == 0 { return 0; }
    if primary(style) == USER {
        let mut storage = Box::write(Box::new_uninit(), dcpu32_gpi::device::CachedWindowPs::default());
        let mut paint = Paint::cached(&mut storage);
        if super::begin_paint(thread, hwnd, &mut paint, None) != 0 {
            draw_user_button(thread, hwnd, style, button, paint.presentation_space());
            super::end_paint(thread, &mut paint);
        }
    } else {
        super::paint_opaque(thread, hwnd, |thread, ps, _| draw_standard_button(thread, hwnd, style, button, ps, bounds));
    }
    0
}

fn draw_user_button(thread: &mut Thread<'_>, hwnd: u32, style: u32, button: State, ps: &mut dcpu32_gpi::Gpi<'_>) {
    let owner = query_window(thread, hwnd, QW_OWNER, 0);
    let Some(procedure) = thread.window_proc(owner) else { return; };
    let id = u32::from(query_window_ushort(thread, hwnd, -1));
    let flags = (if button.highlighted { BDS_HILITED } else { 0 })
        | (if is_window_enabled(thread, hwnd) == 0 { BDS_DISABLED } else { 0 })
        | (if style & BS_DEFAULT != 0 { BDS_DEFAULT } else { 0 });
    let mut request = UserButton {
        window: hwnd,
        presentation_space: core::ptr::from_mut(ps).cast(),
        state: flags,
        old_state: button.last_drawn.unwrap_or(flags),
    };
    state(hwnd, |record| {
        if let Some(button) = record { button.drawing = true; }
    });
    // Both the request and its presentation space are borrowed by this local callback.
    procedure(thread, owner, u32::from(WM_CONTROL), (id | (BN_PAINT << 16)) as usize,
        core::ptr::from_mut(&mut request) as usize);
    state(hwnd, |record| {
        if let Some(button) = record {
            button.last_drawn = Some(flags);
            button.drawing = false;
        }
    });
}

fn draw_standard_button(
    thread: &Thread<'_>, hwnd: u32, style: u32, button: State, ps: &mut dcpu32_gpi::Gpi<'_>, mut bounds: RectL,
) {
    super::super::fill_rect(Some(ps), Some(&bounds), -14);
    if matches!(primary(style), CHECK..=AUTO_THREE_STATE) {
        let side = bounds.top.min(MARK_SIZE);
        let bottom = (bounds.top - side) / 2;
        let mark = RectL::new(0, bottom, side, bottom + side);
        super::super::draw_border(thread, Some(ps), Some(&mark), 1, 1, -1, -14, 0);
        if button.check != 0 && side > 4 {
            let selected = RectL::new(3, bottom + 3, side - 3, if button.check == 1 { bottom + side - 3 } else { bottom + side / 2 });
            super::super::fill_rect(Some(ps), Some(&selected), -1);
        }
        bounds.left = side + MARK_GAP;
    } else if let edge @ 1..=2 = border_width(style) {
        super::super::draw_border(thread, Some(ps), Some(&bounds), edge, edge, -1, -14, 0);
    }
    let flags = DT_VCENTER | DT_MNEMONIC | if bounds.left == 0 { DT_CENTER } else { 0 };
    let halftone = image_style(style) && is_window_enabled(thread, hwnd) == 0;
    WINDOWS.with_table(|table| {
        let Some(entry) = table.procedures.iter().flatten().find(|entry| entry.hwnd == hwnd) else { return; };
        let text = caption(style, entry.title.as_deref().unwrap_or_default());
        let mut area = bounds;
        if image_style(style) {
            if let Some(image) = &entry.button_image {
                let caption_height = super::super::draw_text::button_label_size(text).y;
                let image_area = Rect::new(area.left, area.bottom + caption_height, area.right, area.top);
                draw_image(ps, image, style, image_area, halftone);
                area.top = area.bottom + caption_height;
            }
        }
        if !text.is_empty() {
            unsafe {
                super::super::draw_text::draw_text(thread, Some(ps), text.len() as i32, text.as_ptr(),
                    Some(&mut area), -1, -14, flags);
            }
        }
    });
    if button.highlighted { super::super::invert_rect(Some(ps), Some(&bounds)); }
}

fn centered(area: Rect, width: i32, height: i32) -> Rect {
    let x = area.left + (area.width() - width) / 2;
    let y = area.bottom + (area.height() - height) / 2;
    Rect::new(x, y, x + width, y + height)
}

impl Image {
    fn size(&self, style: u32) -> Option<Point> {
        match self {
            Self::Bitmap(bitmap) => Some(Point::new(i32::from(bitmap.info.width), i32::from(bitmap.info.height))),
            Self::Icon(icon) => {
                let info = icon.bitmap()?.parameters();
                let divisor = if style & BS_MINIICON == 0 { 1 } else { 2 };
                Some(Point::new(i32::from(info.width) / divisor, i32::from(info.height) / (2 * divisor)))
            }
        }
    }
}

fn draw_image(ps: &mut Gpi<'_>, image: &Image, style: u32, area: Rect, halftone: bool) {
    if area.is_empty() { return; }
    let Some(Point { x: width, y: height }) = image.size(style) else { return; };
    match image {
        Image::Bitmap(bitmap) => {
            let Some(bitmap) = bitmap.view() else { return; };
            let source = Rect::new(0, 0, width, height);
            let _ = ps.draw_device_bitmap(&bitmap, source, centered(area, width, height), None, false, halftone);
        }
        Image::Icon(icon) => {
            icon.draw_in(ps, centered(area, width, height), if halftone { DP_HALFTONED } else { 0 });
        }
    }
}
