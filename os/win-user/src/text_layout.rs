use core::num::NonZeroU32;
use dcpu32_gdi::{DcHandle, Error, Gdi, Point, Rect};

pub(crate) const OEM_TEXT_BUFFER_BYTES: usize = 128;

fn buffered_text(bytes: &[u8]) -> &[u8] {
    &bytes[..bytes.len().min(OEM_TEXT_BUFFER_BYTES)]
}

/// USER.354 draws the counted prefix that fits in the OEM text buffer.
pub fn buffered_text_out(gdi: &mut Gdi<'_>, dc: DcHandle, origin: Point, bytes: &[u8]) -> Result<(), Error> {
    gdi.text_out(dc, origin, buffered_text(bytes))
}

/// USER.355 measures the same prefix as USER.354.
pub fn buffered_text_extent(gdi: &Gdi<'_>, dc: DcHandle, bytes: &[u8]) -> Result<Point, Error> {
    gdi.text_extent(dc, buffered_text(bytes))
}

pub const DEFAULT_TAB_COLUMNS: u32 = 8;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TextAlignment {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TextVertical {
    #[default]
    Top,
    Center,
    Bottom,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TextFormat {
    pub horizontal: TextAlignment,
    /// Applies to single-line text.
    pub vertical: TextVertical,
    pub single_line: bool,
    pub word_break: bool,
    pub clip: bool,
    pub external_leading: bool,
    /// Expand tabs using this many average-width character cells per stop.
    pub tab_columns: Option<NonZeroU32>,
}

impl Default for TextFormat {
    fn default() -> Self {
        Self {
            horizontal: TextAlignment::Left,
            vertical: TextVertical::Top,
            single_line: false,
            word_break: false,
            clip: true,
            external_leading: false,
            tab_columns: None,
        }
    }
}

/// Draw text with the selected GDI font and colors in a logical rectangle.
pub fn draw_text(
    gdi: &mut Gdi<'_>,
    dc: DcHandle,
    rect: Rect,
    text: &[u8],
    format: TextFormat,
) -> Result<(), Error> {
    if rect.is_empty() || text.is_empty() {
        return Ok(());
    }
    if !format.clip {
        return draw_text_contents(gdi, dc, rect, text, format);
    }
    let state = gdi.save_dc(dc)?;
    let result = gdi
        .intersect_clip_rect(dc, rect)
        .and_then(|_| draw_text_contents(gdi, dc, rect, text, format));
    result.and(gdi.restore_dc(dc, state))
}

pub(crate) fn draw_text_contents(
    gdi: &mut Gdi<'_>,
    dc: DcHandle,
    rect: Rect,
    text: &[u8],
    format: TextFormat,
) -> Result<(), Error> {
    if rect.is_empty() || text.is_empty() {
        return Ok(());
    }
    let metrics = gdi.text_metrics(dc)?;
    let height = i64::from(metrics.height.max(1));
    let tab_width = format
        .tab_columns
        .map(|columns| {
            i64::from(metrics.average_width.max(1))
                .checked_mul(i64::from(columns.get()))
                .ok_or(Error::Overflow)
        })
        .transpose()?;
    if format.single_line {
        let width = line_width(gdi, dc, text, tab_width)?;
        let x = line_left(rect, width, format.horizontal)?;
        let space = i64::from(rect.bottom) - i64::from(rect.top) - height;
        let offset = match format.vertical {
            TextVertical::Top => 0,
            TextVertical::Center => space.div_euclid(2),
            TextVertical::Bottom => space,
        };
        let y = to_coord(i64::from(rect.top) + offset)?;
        return paint_line(gdi, dc, Point::new(x, y), text, tab_width);
    }
    let step = height
        + if format.external_leading {
            i64::from(metrics.external_leading)
        } else {
            0
        };
    let width = i64::from(rect.right) - i64::from(rect.left);
    let mut y = i64::from(rect.top);
    for mut remaining in hard_lines(text) {
        loop {
            if format.clip && y >= i64::from(rect.bottom) {
                return Ok(());
            }
            let (end, line_width) = if format.word_break {
                wrap_line(gdi, dc, remaining, width, tab_width)?
            } else {
                (remaining.len(), line_width(gdi, dc, remaining, tab_width)?)
            };
            if end != 0 {
                let x = line_left(rect, line_width, format.horizontal)?;
                paint_line(
                    gdi,
                    dc,
                    Point::new(x, to_coord(y)?),
                    &remaining[..end],
                    tab_width,
                )?;
            }
            y = y.checked_add(step).ok_or(Error::Overflow)?;
            if end == remaining.len() {
                break;
            }
            remaining = remaining[end..].trim_ascii_start();
            if remaining.is_empty() {
                break;
            }
        }
    }
    Ok(())
}

pub(crate) fn wrapped_line_count(
    gdi: &mut Gdi<'_>,
    dc: DcHandle,
    text: &[u8],
    width: i32,
) -> Result<Option<i32>, Error> {
    let mut count = 0i32;
    for mut remaining in hard_lines(text) {
        loop {
            let (end, extent) = wrap_line(gdi, dc, remaining, i64::from(width), None)?;
            if extent > i64::from(width) {
                return Ok(None);
            }
            count = count.checked_add(1).ok_or(Error::Overflow)?;
            remaining = remaining[end..].trim_ascii_start();
            if remaining.is_empty() {
                break;
            }
        }
    }
    Ok(Some(count))
}

fn hard_lines(mut text: &[u8]) -> impl Iterator<Item = &[u8]> {
    fn newline(byte: u8) -> bool {
        matches!(byte, b'\r' | b'\n')
    }
    core::iter::from_fn(move || {
        if text.is_empty() {
            return None;
        }
        let end = text
            .iter()
            .position(|&byte| newline(byte))
            .unwrap_or(text.len());
        let (line, rest) = text.split_at(end);
        text = match rest {
            [first, second, tail @ ..] if newline(*second) && first != second => tail,
            [_, tail @ ..] => tail,
            [] => &[],
        };
        Some(line)
    })
}

fn wrap_line(
    gdi: &mut Gdi<'_>,
    dc: DcHandle,
    text: &[u8],
    width: i64,
    tab_width: Option<i64>,
) -> Result<(usize, i64), Error> {
    let gap = |byte| byte == b' ' || (tab_width.is_some() && byte == b'\t');
    let mut previous = (0, 0);
    for end in 1..=text.len() {
        if end < text.len() && (!gap(text[end]) || gap(text[end - 1])) {
            continue;
        }
        let measured = line_width(gdi, dc, &text[..end], tab_width)?;
        if measured > width {
            return Ok(if previous.0 == 0 {
                (end, measured)
            } else {
                previous
            });
        }
        previous = (end, measured);
    }
    Ok(previous)
}

fn line_width(
    gdi: &mut Gdi<'_>,
    dc: DcHandle,
    text: &[u8],
    tab_width: Option<i64>,
) -> Result<i64, Error> {
    if let Some(tab) = tab_width.filter(|_| text.contains(&b'\t')) {
        measure_tabbed(gdi, dc, text, tab)
    } else {
        Ok(i64::from(gdi.text_extent(dc, text)?.x))
    }
}

#[inline(never)]
fn measure_tabbed(
    gdi: &mut Gdi<'_>,
    dc: DcHandle,
    text: &[u8],
    tab: i64,
) -> Result<i64, Error> {
    let saved = gdi.save_dc(dc)?;
    let result = layout_tabs(gdi, dc, text, tab, None);
    let restored = gdi.restore_dc(dc, saved);
    result.and_then(|width| restored.map(|()| width))
}

fn paint_line(
    gdi: &mut Gdi<'_>,
    dc: DcHandle,
    start: Point,
    text: &[u8],
    tab_width: Option<i64>,
) -> Result<(), Error> {
    if let Some(tab) = tab_width.filter(|_| text.contains(&b'\t')) {
        layout_tabs(gdi, dc, text, tab, Some(start)).map(|_| ())
    } else {
        gdi.text_out(dc, start, text)
    }
}

fn layout_tabs(
    gdi: &mut Gdi<'_>,
    dc: DcHandle,
    text: &[u8],
    tab: i64,
    start: Option<Point>,
) -> Result<i64, Error> {
    let mut runs = text.split(|&byte| byte == b'\t').peekable();
    let mut x = 0i64;
    while let Some(run) = runs.next() {
        if !run.is_empty() {
            let width = if let Some(start) = start {
                let at = i64::from(start.x).checked_add(x).ok_or(Error::Overflow)?;
                let width = gdi.text_extent(dc, run)?.x;
                gdi.text_out(dc, Point::new(to_coord(at)?, start.y), run)?;
                width
            } else {
                gdi.continuing_text_extent(dc, run)?.x
            };
            x = x.checked_add(i64::from(width)).ok_or(Error::Overflow)?;
        }
        if runs.peek().is_some() {
            let remaining = tab - x.rem_euclid(tab);
            x = x.checked_add(remaining).ok_or(Error::Overflow)?;
        }
    }
    Ok(x)
}

fn line_left(rect: Rect, width: i64, alignment: TextAlignment) -> Result<i32, Error> {
    let space = (i64::from(rect.right) - i64::from(rect.left))
        .checked_sub(width)
        .ok_or(Error::Overflow)?;
    let offset = match alignment {
        TextAlignment::Left => 0,
        TextAlignment::Center => space.div_euclid(2),
        TextAlignment::Right => space,
    };
    to_coord(
        i64::from(rect.left)
            .checked_add(offset)
            .ok_or(Error::Overflow)?,
    )
}

fn to_coord(value: i64) -> Result<i32, Error> {
    i32::try_from(value).map_err(|_| Error::Overflow)
}
