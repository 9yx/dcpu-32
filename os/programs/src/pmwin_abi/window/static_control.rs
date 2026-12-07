use dcpu32_gpi::{bitmap::{Bitmap, BitmapResource}, Gpi, Point, Rect};
use dcpu32_win_user::pmwin::{
    ClassInfo, CreateWindow, Paint, RectL, Thread, DB_INTERIOR, DT_BOTTOM, DT_CENTER, DT_ERASERECT,
    DT_EXTERNALLEADING, DT_HALFTONE, DT_MNEMONIC, DT_RIGHT, DT_VCENTER, DT_WORDBREAK,
    PointerImage, WindowPos, HWND_DESKTOP, SWP_SIZE, WM_ADJUSTWINDOWPOS, WM_CHAR,
    WM_CREATE, WM_ENABLE, WM_MATCHMNEMONIC, WM_PAINT, WM_QUERYDLGCODE,
};

use super::{alloc::boxed::Box, begin_paint, control_bitmap::{ControlBitmap, ResourceBitmap},
    dialog, end_paint, frame, invalidate_rect, is_window_enabled, pointer,
    query_window_rect, query_window_ulong, store_title, with_title, WINDOWS};
use super::super::{draw_border, draw_text, fill_rect};

const SS_TEXT: u32 = 1;
const SS_GROUPBOX: u32 = 2;
const SS_ICON: u32 = 3;
const SS_BITMAP: u32 = 4;
const SS_FGNDRECT: u32 = 5;
const SS_HALFTONERECT: u32 = 6;
const SS_BKGNDRECT: u32 = 7;
const SS_FGNDFRAME: u32 = 8;
const SS_HALFTONEFRAME: u32 = 9;
const SS_BKGNDFRAME: u32 = 10;
const SS_SYSICON: u32 = 11;

const SM_SETHANDLE: u32 = 0x0100;
const SM_QUERYHANDLE: u32 = 0x0101;
use dcpu32_user::ninep::pm_queue::{CS_HITTEST, HT_TRANSPARENT, WM_HITTEST};
const DLGC_STATIC: usize = 0x0008;
const SYSCLR_WINDOWSTATICTEXT: i32 = -26;
const SYSCLR_BACKGROUND: i32 = -24;
const SYSCLR_WINDOW: i32 = -20;
const SYSCLR_WINDOWFRAME: i32 = -19;

pub(super) const CLASS: ClassInfo = ClassInfo { proc: Some(procedure), style: CS_HITTEST, window_data: 0 };

fn kind(style: u32) -> u32 { style & 0x007f }

pub(super) fn local_pointer_message(message: u32) -> bool {
    matches!(message, WM_CREATE | SM_SETHANDLE | SM_QUERYHANDLE)
}

pub(super) fn image_style(style: u32) -> bool {
    matches!(kind(style), SS_ICON | SS_BITMAP | SS_SYSICON)
}

pub(super) enum Image {
    ResourceBitmap(ResourceBitmap),
    Bitmap(usize, ControlBitmap),
    Icon(u32, Box<PointerImage>, bool),
}

impl Image {
    fn handle(&self) -> usize {
        match self {
            Self::ResourceBitmap(bitmap) => bitmap.bitmap() as *const Bitmap<'_> as usize,
            Self::Bitmap(handle, _) => *handle,
            Self::Icon(handle, _, _) => *handle as usize,
        }
    }

    pub(super) fn owned_pointer(&self) -> Option<u32> {
        match self {
            Self::Icon(handle, _, true) => Some(*handle),
            _ => None,
        }
    }

    fn size(&self) -> Option<Point> {
        let info = match self {
            Self::ResourceBitmap(bitmap) => bitmap.bitmap().parameters(),
            Self::Bitmap(_, bitmap) => bitmap.info,
            Self::Icon(_, icon, _) => {
                let info = icon.bitmap()?.parameters();
                return Some(Point::new(i32::from(info.width), i32::from(info.height) / 2));
            }
        };
        Some(Point::new(i32::from(info.width), i32::from(info.height)))
    }
}

fn with_image<T>(hwnd: u32, action: impl FnOnce(&Image) -> T) -> Option<T> {
    WINDOWS.with_table(|table| {
        let entry = table.procedures.iter().flatten().find(|entry| entry.hwnd == hwnd)?;
        entry.static_image.as_ref().map(action)
    }).flatten()
}

fn install_image(hwnd: u32, image: Option<Image>) -> bool {
    let resource = image.as_ref().and_then(Image::owned_pointer);
    let installed = WINDOWS.with_table(|table| {
        let Some(entry) = table.procedures.iter_mut().flatten().find(|entry| entry.hwnd == hwnd)
        else { return false; };
        let previous = core::mem::replace(&mut entry.static_image, image);
        if let Some(handle) = previous.as_ref().and_then(Image::owned_pointer) {
            table.pointers.retain(|(id, _)| *id != handle);
        }
        true
    }).unwrap_or(false);
    if !installed {
        if let Some(handle) = resource { pointer::destroy(handle); }
    }
    installed
}

#[inline(never)]
pub(super) fn initialize_image(hwnd: u32, style: u32, module: Option<&[u8]>) -> bool {
    if !image_style(style) { return true; }
    let Some(id) = with_title(hwnd, |text| {
        if let [0xff, low, high] = text {
            return Some(u16::from_le_bytes([*low, *high]));
        }
        let number = text.strip_prefix(b"#").filter(|s| s.iter().all(u8::is_ascii_digit))?;
        core::str::from_utf8(number).ok()?.parse::<u16>().ok()
    }) else { return false; };
    let Some(id) = id else { return true; };
    if kind(style) == SS_BITMAP {
        let Some(bitmap) = module.and_then(|m| BitmapResource::from_module(m, id).ok().flatten())
            .and_then(ControlBitmap::copy).and_then(ResourceBitmap::new)
        else { return false; };
        return install_image(hwnd, Some(Image::ResourceBitmap(bitmap)));
    }
    let owned = kind(style) == SS_ICON;
    let handle = if owned {
        module.map_or(0, |file| pointer::load_resource(HWND_DESKTOP, file, id))
    } else {
        i16::try_from(id).map_or(0, |id| pointer::query_system(HWND_DESKTOP, id, 0))
    };
    let Some(icon) = pointer::query(handle) else {
        if owned { pointer::destroy(handle); }
        return false;
    };
    install_image(hwnd, Some(Image::Icon(handle, Box::new(icon), owned)))
}

#[inline(never)]
fn set_handle(thread: &Thread<'_>, hwnd: u32, style: u32, handle: usize) -> usize {
    if with_image(hwnd, |image| {
        image.handle() == handle && (matches!(image, Image::ResourceBitmap(_)) || image.owned_pointer().is_some())
    }) == Some(true) {
        invalidate_rect(thread, hwnd, None, 0);
        return handle;
    }
    let image = if handle == 0 {
        None
    } else if kind(style) == SS_BITMAP {
        let bitmap = handle as *const Bitmap<'_>;
        if !bitmap.is_aligned() { return 0; }
        // Only a synchronous native call may lend a GPI bitmap to the control.
        let Some(snapshot) = ControlBitmap::from_bitmap(unsafe { &*bitmap }) else { return 0; };
        Some(Image::Bitmap(handle, snapshot))
    } else {
        let Ok(handle) = u32::try_from(handle) else { return 0; };
        let Some(icon) = pointer::query(handle) else { return 0; };
        Some(Image::Icon(handle, Box::new(icon), false))
    };
    if !install_image(hwnd, image) { return 0; }
    invalidate_rect(thread, hwnd, None, 0);
    handle
}

pub(in crate::pmwin_abi) extern "C" fn procedure(
    thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize,
) -> usize {
    match message {
        WM_PAINT => paint(thread, hwnd),
        WM_CREATE => {
            let Some(create) = (unsafe { (second as *const CreateWindow).as_ref() }) else { return 1; };
            if image_style(create.style) && !create.text.is_null() && unsafe { create.text.read() } == 0xff {
                // The native static-image title starts with a three-byte resource ID.
                // The dialog adapter checks the counted title before invoking this call.
                let resource = unsafe { core::slice::from_raw_parts(create.text, 3) };
                return usize::from(!store_title(hwnd, resource));
            }
            dialog::control_text(thread, hwnd, message, first, second)
        }
        SM_QUERYHANDLE if image_style(query_window_ulong(thread, hwnd, -2)) => {
            with_image(hwnd, Image::handle).unwrap_or_default()
        }
        SM_SETHANDLE => {
            let style = query_window_ulong(thread, hwnd, -2);
            if image_style(style) { set_handle(thread, hwnd, style, first) } else { 0 }
        }
        WM_ADJUSTWINDOWPOS if image_style(query_window_ulong(thread, hwnd, -2)) => {
            let Some(size) = with_image(hwnd, Image::size).flatten() else { return 0; };
            // Window placement supplies a mutable SWP in the caller's address space.
            let Some(position) = (unsafe { (first as *mut WindowPos).as_mut() }) else { return 0; };
            if position.flags & SWP_SIZE == 0 { return 0; }
            position.width = size.x;
            position.height = size.y;
            1
        }
        WM_ENABLE => { invalidate_rect(thread, hwnd, None, 0); 0 }
        WM_HITTEST if matches!(kind(query_window_ulong(thread, hwnd, -2)),
            SS_GROUPBOX | SS_FGNDRECT..=SS_BKGNDFRAME) => HT_TRANSPARENT as usize,
        WM_QUERYDLGCODE => DLGC_STATIC,
        WM_MATCHMNEMONIC => with_title(hwnd, |text| {
            usize::from(draw_text::mnemonic_matches(text, first as u16))
        }).unwrap_or(0),
        WM_CHAR => dialog::forward_character(thread, hwnd, first, second),
        _ => dialog::control_text(thread, hwnd, message, first, second),
    }
}

fn paint(thread: &mut Thread<'_>, hwnd: u32) -> usize {
    let style = query_window_ulong(thread, hwnd, -2);
    if !matches!(kind(style), 0..=SS_SYSICON) {
        return frame::paint_control(thread, hwnd, Some(hwnd), false, false, -14);
    }
    let mut bounds = RectL::EMPTY;
    if query_window_rect(thread, hwnd, Some(&mut bounds)) == 0 { return 0; }
    let draw = |thread: &Thread<'_>, ps: &mut Gpi<'_>| {
        match kind(style) {
            SS_ICON | SS_BITMAP | SS_SYSICON => {
                fill_rect(Some(ps), Some(&bounds), SYSCLR_WINDOW);
                with_image(hwnd, |image| draw_image(ps, image));
            }
            SS_GROUPBOX => {
                with_title(hwnd, |text| group_box(thread, ps, bounds, text));
            }
            SS_FGNDRECT | SS_BKGNDRECT => {
                let color = if kind(style) == SS_FGNDRECT { SYSCLR_WINDOWSTATICTEXT } else { SYSCLR_BACKGROUND };
                fill_rect(Some(ps), Some(&bounds), color);
            }
            SS_FGNDFRAME | SS_BKGNDFRAME => {
                let color = if kind(style) == SS_FGNDFRAME { SYSCLR_WINDOWFRAME } else { SYSCLR_BACKGROUND };
                draw_border(thread, Some(ps), Some(&bounds), 1, 1, color, SYSCLR_WINDOW, 0);
            }
            SS_HALFTONERECT | SS_HALFTONEFRAME => {
                let (side, flags) = if kind(style) == SS_HALFTONEFRAME { (1, 0) } else { (0, DB_INTERIOR) };
                if ps.set_pattern(6).is_ok() {
                    draw_border(thread, Some(ps), Some(&bounds), side, side, SYSCLR_WINDOWSTATICTEXT, SYSCLR_WINDOW, flags);
                }
            }
            _ => {
                let disabled = is_window_enabled(thread, hwnd) == 0;
                let flags = style & (DT_EXTERNALLEADING | DT_CENTER | DT_RIGHT | DT_VCENTER | DT_BOTTOM
                    | DT_HALFTONE | DT_WORDBREAK) | DT_MNEMONIC | if disabled { DT_HALFTONE } else { 0 };
                if style & DT_ERASERECT != 0 {
                    fill_rect(Some(ps), Some(&bounds), SYSCLR_WINDOW);
                }
                with_title(hwnd, |text| text_lines(thread, ps, bounds, text, flags));
            }
        }
    };
    if matches!(kind(style), SS_ICON | SS_BITMAP | SS_SYSICON | SS_FGNDRECT | SS_BKGNDRECT)
        || (kind(style) == SS_TEXT && style & DT_ERASERECT != 0)
    {
        super::paint_opaque(thread, hwnd, |thread, ps, _| draw(thread, ps));
    } else {
        let mut slot = Box::write(Box::new_uninit(), dcpu32_gpi::device::CachedWindowPs::default());
        let mut paint = Paint::cached(&mut slot);
        if begin_paint(thread, hwnd, &mut paint, None) == 0 { return 0; }
        draw(thread, paint.presentation_space());
        end_paint(thread, &mut paint);
    }
    0
}

fn draw_image(ps: &mut Gpi<'_>, image: &Image) {
    let Some(size) = image.size() else { return; };
    let bounds = Rect::new(0, 0, size.x, size.y);
    match image {
        Image::ResourceBitmap(bitmap) => {
            let _ = ps.draw_device_bitmap(bitmap.bitmap(), bounds, bounds, None, false, false);
        }
        Image::Bitmap(_, bitmap) => {
            if let Some(bitmap) = bitmap.view() {
                let _ = ps.draw_device_bitmap(&bitmap, bounds, bounds, None, false, false);
            }
        }
        Image::Icon(_, icon, _) => { icon.draw_in(ps, bounds, 0); }
    }
}

fn text_lines(thread: &Thread<'_>, ps: &mut Gpi<'_>, mut bounds: RectL, mut text: &[u8], flags: u32) {
    let multiline = flags & DT_WORDBREAK != 0 || text.iter().any(|byte| matches!(byte, b'\r' | b'\n'));
    let line_height = crate::gpi_window_dc::system_font_cell().y;
    if !multiline {
        text_line(thread, ps, bounds, text, flags);
        return;
    }
    let leading = if flags & DT_EXTERNALLEADING != 0 { ps.text_external_leading().unwrap_or(0) } else { 0 };
    let flags = flags & !(DT_VCENTER | DT_BOTTOM);
    while !text.is_empty() && bounds.top > bounds.bottom {
        let line = RectL { bottom: bounds.bottom.max(bounds.top - line_height), ..bounds };
        let count = text_line(thread, ps, line, text, flags);
        if count == 0 || count > text.len() { break; }
        let carriage_return = text.get(count - 1) == Some(&b'\r');
        text = &text[count..];
        if carriage_return { text = text.strip_prefix(b"\n").unwrap_or(text); }
        bounds.top -= line_height + leading;
    }
}

fn text_line(thread: &Thread<'_>, ps: &mut Gpi<'_>, mut bounds: RectL, text: &[u8], flags: u32) -> usize {
    unsafe {
        draw_text::draw_text(thread, Some(ps), text.len() as i32, text.as_ptr(), Some(&mut bounds),
            SYSCLR_WINDOWSTATICTEXT, SYSCLR_WINDOW, flags)
    }.max(0) as usize
}

fn group_box(thread: &Thread<'_>, ps: &mut Gpi<'_>, bounds: RectL, text: &[u8]) {
    let size = draw_text::button_label_size(text);
    let top = bounds.top - size.y / 2;
    if top <= bounds.bottom { return; }
    let left = bounds.left;
    let right = bounds.right;
    let dialogue_border = RectL { top, ..bounds };
    draw_border(thread, Some(ps), Some(&dialogue_border), 1, 1, SYSCLR_WINDOWFRAME, SYSCLR_WINDOW, 0);
    if text.is_empty() || right - left <= 8 { return; }
    let caption = RectL::new(left + 4, bounds.bottom.max(bounds.top - size.y), (left + 6 + size.x).min(right - 1), bounds.top);
    fill_rect(Some(ps), Some(&caption), SYSCLR_WINDOW);
    text_line(thread, ps, RectL { left: caption.left + 1, ..caption }, text, DT_MNEMONIC);
}
