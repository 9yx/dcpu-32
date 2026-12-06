use dcpu32_gpi::Gpi;
use dcpu32_win_user::pmwin::{
    ClassInfo, Paint, RectL, Thread, DB_INTERIOR, DT_BOTTOM, DT_CENTER, DT_ERASERECT,
    DT_EXTERNALLEADING, DT_HALFTONE, DT_MNEMONIC, DT_RIGHT, DT_VCENTER, DT_WORDBREAK,
    WM_CHAR, WM_ENABLE, WM_MATCHMNEMONIC, WM_PAINT, WM_QUERYDLGCODE,
};

use super::{alloc::boxed::Box, begin_paint, dialog, end_paint, frame, invalidate_rect,
    is_window_enabled, query_window_rect, query_window_ulong, with_title};
use super::super::{draw_border, draw_text, fill_rect};

const SS_TEXT: u32 = 1;
const SS_GROUPBOX: u32 = 2;
const SS_FGNDRECT: u32 = 5;
const SS_HALFTONERECT: u32 = 6;
const SS_BKGNDRECT: u32 = 7;
const SS_FGNDFRAME: u32 = 8;
const SS_HALFTONEFRAME: u32 = 9;
const SS_BKGNDFRAME: u32 = 10;

const WM_HITTEST: u32 = 0x000c;
const HT_TRANSPARENT: usize = usize::MAX;
const DLGC_STATIC: usize = 0x0008;
const SYSCLR_WINDOWSTATICTEXT: i32 = -26;
const SYSCLR_BACKGROUND: i32 = -24;
const SYSCLR_WINDOW: i32 = -20;
const SYSCLR_WINDOWFRAME: i32 = -19;

pub(super) const CLASS: ClassInfo = ClassInfo { proc: Some(procedure), style: 0, window_data: 0 };

fn kind(style: u32) -> u32 { style & 0x007f }

pub(in crate::pmwin_abi) extern "C" fn procedure(
    thread: &mut Thread<'_>, hwnd: u32, message: u32, first: usize, second: usize,
) -> usize {
    match message {
        WM_PAINT => paint(thread, hwnd),
        WM_ENABLE => { invalidate_rect(thread, hwnd, None, 0); 0 }
        WM_HITTEST if matches!(kind(query_window_ulong(thread, hwnd, -2)),
            SS_GROUPBOX | SS_FGNDRECT..=SS_BKGNDFRAME) => HT_TRANSPARENT,
        WM_QUERYDLGCODE => DLGC_STATIC,
        WM_MATCHMNEMONIC => with_title(hwnd, |text| {
            usize::from(draw_text::mnemonic_matches(text, first as u16))
        }).unwrap_or(0),
        WM_CHAR => dialog::forward_character(thread, hwnd, first, second),
        _ => dialog::control_text(thread, hwnd, message, first, second),
    }
}

fn paint(thread: &Thread<'_>, hwnd: u32) -> usize {
    let style = query_window_ulong(thread, hwnd, -2);
    if !matches!(kind(style), 0 | SS_TEXT | SS_GROUPBOX | SS_FGNDRECT..=SS_BKGNDFRAME) {
        return frame::paint_control(thread, hwnd, Some(hwnd), false, false);
    }
    let mut bounds = RectL::EMPTY;
    if query_window_rect(thread, hwnd, Some(&mut bounds)) == 0 { return 0; }
    let mut slot = Box::write(Box::new_uninit(), dcpu32_gpi::device::CachedWindowPs::default());
    let mut paint = Paint::cached(&mut slot);
    if begin_paint(thread, hwnd, &mut paint, None) == 0 { return 0; }
    if let Some(ps) = paint.try_presentation_space() {
        match kind(style) {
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
    }
    end_paint(thread, &mut paint);
    0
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
