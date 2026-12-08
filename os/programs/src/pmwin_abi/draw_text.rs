extern crate alloc;

use alloc::{borrow::Cow, vec::Vec};

use dcpu32_gpi::{font::FormattedText, Gpi, GpiError, GpiResult, Point, Rect};
use dcpu32_win_user::pmwin::{
    RectL, Thread, DT_BOTTOM, DT_CENTER, DT_ERASERECT, DT_EXTERNALLEADING, DT_HALFTONE,
    DT_MNEMONIC, DT_QUERYEXTENT, DT_RIGHT, DT_STRIKEOUT, DT_TEXTATTRS, DT_UNDERSCORE,
    DT_VCENTER, DT_WORDBREAK,
};

const FLAGS: u32 = DT_BOTTOM | DT_CENTER | DT_ERASERECT | DT_EXTERNALLEADING | DT_HALFTONE
    | DT_MNEMONIC | DT_QUERYEXTENT | DT_RIGHT | DT_STRIKEOUT | DT_TEXTATTRS | DT_UNDERSCORE
    | DT_VCENTER | DT_WORDBREAK;
const WINDOW_COLOR: i32 = -20;

pub(super) unsafe extern "C" fn draw_text(
    thread: &Thread<'_>, ps: Option<&mut Gpi<'_>>, count: i32, text: *const u8,
    rect: Option<&mut RectL>, foreground: i32, background: i32, flags: u32,
) -> i32 {
    let (Some(ps), Some(rect)) = (ps, rect) else { return 0; };
    if flags & !FLAGS != 0 {
        thread.record_error(0x0008_1019, &[c"WinDrawText received an invalid flag."]);
        return 0;
    }
    if count < -1 || count != 0 && text.is_null() {
        thread.record_error(0x0008_2081, &[c"WinDrawText received an invalid character count or pointer."]);
        return 0;
    }
    let text = match count {
        -1 => unsafe { core::ffi::CStr::from_ptr(text.cast()) }.to_bytes(),
        0 => &[],
        _ => unsafe { core::slice::from_raw_parts(text, count as usize) },
    };
    match format_text(ps, text, rect, foreground, background, flags, true) {
        Ok(length) => length,
        Err(error) => {
            thread.record_error(0x0008_0000 | u32::from(error.0), &[c"WinDrawText could not format or paint the line."]);
            0
        }
    }
}

fn format_text(
    ps: &mut Gpi<'_>, text: &[u8], rect: &mut RectL, foreground: i32, background: i32,
    flags: u32, allow_system: bool,
) -> GpiResult<i32> {
    crate::gpi_window_dc::select_system_font(ps)?;
    let (text, prefix) = line_text(first_line(text), flags & DT_MNEMONIC != 0)?;
    #[cfg(feature = "fontations")]
    let system = if allow_system && ps.uses_device_system_text() { crate::opentype::SystemText::load() } else { None };
    #[cfg(not(feature = "fontations"))]
    let _ = allow_system;
    let measure = |bytes: &[u8]| {
        #[cfg(feature = "fontations")]
        if let Some(system) = &system {
            return system.extent(bytes).map(|(bounds, _)| bounds);
        }
        measure_image_font(ps, bytes)
    };
    let clip = super::device_rect(*rect);
    let width = clip.right.saturating_sub(clip.left);
    let height = clip.top.saturating_sub(clip.bottom);
    let (visible, consumed) = if flags & DT_WORDBREAK != 0 {
        word_prefix(measure, &text, width)?
    } else {
        (text.len(), text.len())
    };
    let bytes = &text[..visible];
    let consumed = consumed + usize::from(prefix.is_some_and(|index| index < consumed));
    let consumed = i32::try_from(consumed).map_err(|_| GpiError::INVALID_PARAMETER)?;
    let bounds = measure(bytes)?;
    let text_width = bounds.right.saturating_sub(bounds.left);
    let text_height = bounds.top.saturating_sub(bounds.bottom);
    let left = match flags & (DT_CENTER | DT_RIGHT) {
        DT_CENTER => clip.left.saturating_add(width.saturating_sub(text_width).div_euclid(2)),
        DT_RIGHT => clip.right.saturating_sub(text_width),
        _ => clip.left,
    };
    let bottom = match flags & (DT_VCENTER | DT_BOTTOM) {
        DT_VCENTER => clip.bottom.saturating_add(height.saturating_sub(text_height).div_euclid(2)),
        DT_BOTTOM => clip.bottom,
        _ => clip.top.saturating_sub(text_height),
    };
    if flags & DT_QUERYEXTENT != 0 {
        let leading = if flags & (DT_EXTERNALLEADING | DT_VCENTER | DT_BOTTOM) == DT_EXTERNALLEADING {
            #[cfg(feature = "fontations")]
            if let Some(system) = &system {
                system.extent(bytes)?.1
            } else {
                ps.text_external_leading()?
            }
            #[cfg(not(feature = "fontations"))]
            ps.text_external_leading()?
        } else {
            0
        };
        *rect = RectL::new(left, bottom.saturating_sub(leading), left.saturating_add(text_width),
            bottom.saturating_add(text_height));
    } else if !clip.is_empty() {
        let colors = (flags & DT_TEXTATTRS == 0).then_some((foreground, background));
        let erase = (flags & DT_ERASERECT != 0).then_some(WINDOW_COLOR);
        let (ink, paper) = colors.unwrap_or_else(|| ps.formatted_text_colors());
        if erase.is_some() || [ink, paper].iter().any(|color| (-26..=-10).contains(color)) {
            ps.set_system_colors(super::window::system_colors().ok_or(GpiError::DEVICE_ERROR)?);
        }
        let line = FormattedText {
            text: bytes,
            start: Point::new(left.saturating_sub(bounds.left), bottom.saturating_sub(bounds.bottom)),
            clip,
            colors,
            erase,
            halftone: flags & DT_HALFTONE != 0,
            underline: if flags & DT_UNDERSCORE != 0 {
                Some(0..bytes.len())
            } else {
                prefix.filter(|&index| index < bytes.len() && bytes[index] != b'~')
                    .map(|index| index..index + 1)
            },
            strikeout: flags & DT_STRIKEOUT != 0,
        };
        #[cfg(feature = "fontations")]
        if let Some(system) = &system {
            system.paint(ps, &line)?;
            return Ok(consumed);
        }
        ps.paint_formatted_text(&line)?;
    }
    Ok(consumed)
}

pub(super) fn paint_entry_image_text(ps: &mut Gpi<'_>, bytes: &[u8], mut clip: RectL, ink: i32, paper: i32) {
    let _ = format_text(ps, bytes, &mut clip, ink, paper, DT_VCENTER, false);
}

fn first_line(text: &[u8]) -> &[u8] {
    // Include the line terminator in the byte count returned by WinDrawText.
    let end = text.iter().position(|&byte| matches!(byte, b'\r' | b'\n')).map_or(text.len(), |i| i + 1);
    &text[..end]
}

pub(super) fn button_label_size(text: &[u8]) -> Point {
    let line = first_line(text);
    if line.is_empty() { return Point::default(); }
    #[cfg(feature = "fontations")]
    if let Some(system) = crate::opentype::SystemText::load() {
        if let Ok((text, _)) = line_text(line, true) {
            if let Ok((bounds, _)) = system.extent(&text) {
                return Point::new(bounds.right, bounds.top.saturating_sub(bounds.bottom));
            }
        }
    }
    let mnemonic = mnemonic_prefix(line).is_some();
    let cell = crate::gpi_window_dc::system_font_cell();
    Point::new(cell.x * (line.len() as i32 - i32::from(mnemonic)), cell.y)
}

fn mnemonic_prefix(line: &[u8]) -> Option<usize> {
    let printable = line.len() - usize::from(matches!(line.last(), Some(b'\r' | b'\n')));
    line[..printable].windows(2).position(|pair| pair[0] == b'~')
}

pub(super) fn mnemonic_matches(text: &[u8], key: u16) -> bool {
    let line = first_line(text);
    let Some(prefix) = mnemonic_prefix(line) else { return false; };
    let marked = line[prefix + 1];
    marked != b'~' && u8::try_from(key).is_ok_and(|key| marked.eq_ignore_ascii_case(&key))
}

fn measure_image_font(ps: &Gpi<'_>, text: &[u8]) -> GpiResult<Rect> {
    let mut corners = [Point::default(); 4];
    ps.query_text_box(None, if text.is_empty() { b" " } else { text }, &mut corners)?;
    let bottom = corners.iter().map(|point| point.y).min().unwrap();
    let top = corners.iter().map(|point| point.y).max().unwrap();
    let (left, right) = if text.is_empty() { (0, 0) } else {
        (corners.iter().map(|point| point.x).min().unwrap(), corners.iter().map(|point| point.x).max().unwrap())
    };
    Ok(Rect::new(left, bottom, right, top))
}

fn word_prefix(measure: impl Fn(&[u8]) -> GpiResult<Rect>, text: &[u8], width: i32) -> GpiResult<(usize, usize)> {
    let spaces = |offset: usize| text[offset..].iter().take_while(|&&byte| byte == b' ').count();
    let mut start = spaces(0);
    if start == text.len() { return Ok((start, start)); }
    let mut selected = (0, 0);
    while start < text.len() {
        let end = start + text[start..].iter().take_while(|&&byte| byte != b' ').count();
        let bounds = measure(&text[..end])?;
        if selected.1 != 0 && bounds.right.saturating_sub(bounds.left) > width { break; }
        start = end + spaces(end);
        selected = (end, start);
        if bounds.right.saturating_sub(bounds.left) > width { break; }
    }
    Ok(selected)
}

fn line_text(text: &[u8], enabled: bool) -> GpiResult<(Cow<'_, [u8]>, Option<usize>)> {
    let terminator = matches!(text.last(), Some(b'\r' | b'\n'));
    let printable = text.len() - usize::from(terminator);
    let prefix = if enabled { mnemonic_prefix(text) } else { None };
    if prefix.is_none() && !terminator { return Ok((Cow::Borrowed(text), None)); }
    let mut plain = Vec::new();
    plain.try_reserve_exact(text.len() - usize::from(prefix.is_some())).map_err(|_| GpiError::CAPACITY)?;
    if let Some(prefix) = prefix {
        plain.extend_from_slice(&text[..prefix]);
        plain.extend_from_slice(&text[prefix + 1..printable]);
    } else {
        plain.extend_from_slice(&text[..printable]);
    }
    if terminator { plain.push(b' '); }
    Ok((Cow::Owned(plain), prefix))
}
