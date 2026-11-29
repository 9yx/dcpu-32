use dcpu32_gdi::{DcHandle, Error, Gdi, Point, Rect};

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
    if format.single_line {
        let mut width = 0i64;
        let runs = text.split(|&byte| byte == b'\r' || byte == b'\n');
        for run in runs.clone() {
            width = width
                .checked_add(i64::from(gdi.text_extent(dc, run)?.x))
                .ok_or(Error::Overflow)?;
        }
        let mut x = line_left(rect, width, format.horizontal)?;
        let space = i64::from(rect.bottom) - i64::from(rect.top) - height;
        let offset = match format.vertical {
            TextVertical::Top => 0,
            TextVertical::Center => space / 2,
            TextVertical::Bottom => space,
        };
        let y = to_coord(i64::from(rect.top) + offset)?;
        for run in runs.filter(|run| !run.is_empty()) {
            gdi.text_out(dc, Point::new(x, y), run)?;
            x = x
                .checked_add(gdi.text_extent(dc, run)?.x)
                .ok_or(Error::Overflow)?;
        }
        return Ok(());
    }
    let step = height
        + if format.external_leading {
            i64::from(metrics.external_leading)
        } else {
            0
        };
    let width = i64::from(rect.right) - i64::from(rect.left);
    let mut y = i64::from(rect.top);
    for paragraph in text.split(|&byte| byte == b'\n') {
        let mut remaining = paragraph.strip_suffix(b"\r").unwrap_or(paragraph);
        loop {
            if format.clip && y >= i64::from(rect.bottom) {
                return Ok(());
            }
            let (end, line_width) = if format.word_break {
                wrap_line(gdi, dc, remaining, width)?
            } else {
                (remaining.len(), gdi.text_extent(dc, remaining)?.x)
            };
            if end != 0 {
                let x = line_left(rect, i64::from(line_width), format.horizontal)?;
                gdi.text_out(dc, Point::new(x, to_coord(y)?), &remaining[..end])?;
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

fn wrap_line(gdi: &Gdi<'_>, dc: DcHandle, text: &[u8], width: i64) -> Result<(usize, i32), Error> {
    let mut previous = (0, 0);
    for end in 1..=text.len() {
        if end < text.len() && (text[end] != b' ' || text[end - 1] == b' ') {
            continue;
        }
        let measured = gdi.text_extent(dc, &text[..end])?.x;
        if i64::from(measured) > width {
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

fn line_left(rect: Rect, width: i64, alignment: TextAlignment) -> Result<i32, Error> {
    let space = i64::from(rect.right) - i64::from(rect.left) - width;
    let offset = match alignment {
        TextAlignment::Left => 0,
        TextAlignment::Center => space / 2,
        TextAlignment::Right => space,
    };
    to_coord(i64::from(rect.left) + offset)
}

fn to_coord(value: i64) -> Result<i32, Error> {
    i32::try_from(value).map_err(|_| Error::Overflow)
}
