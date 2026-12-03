use alloc::vec::Vec;
use dcpu32_user::{EINVAL, ENOMEM, EOVERFLOW};

#[derive(Clone, Copy)]
pub(super) struct Tabs {
    pub byte: u8,
    pub gap: usize,
}

impl Tabs {
    pub const DEFAULT: Self = Self { byte: b'\t', gap: 8 };

    fn advance(self, position: usize) -> usize {
        self.gap - position % self.gap
    }
}

pub(super) struct Options<'a> {
    pub first_page: u64,
    pub columns: usize,
    pub across: bool,
    pub merge: bool,
    pub double: bool,
    pub form_feed: bool,
    pub header: Option<&'a [u8]>,
    pub length: usize,
    pub input_tabs: Option<Tabs>,
    pub output_tabs: Option<Tabs>,
    pub numbers: Option<(u8, usize)>,
    pub offset: usize,
    pub pause_each: bool,
    pub pause_first: bool,
    pub quiet: bool,
    pub separator: Option<u8>,
    pub plain: bool,
    pub width: Option<usize>,
}

impl Default for Options<'_> {
    fn default() -> Self {
        Self {
            first_page: 1, columns: 1, across: false, merge: false, double: false,
            form_feed: false, header: None, length: 66, input_tabs: None, output_tabs: None,
            numbers: None, offset: 0, pause_each: false, pause_first: false, quiet: false,
            separator: None, plain: false, width: None,
        }
    }
}

pub(super) trait Io {
    fn line(&mut self, stream: usize) -> Result<Option<&[u8]>, u32>;
    fn write(&mut self, bytes: &[u8]) -> Result<(), u32>;
    fn pause(&mut self) -> Result<(), u32>;
}

type Page = Vec<Option<Vec<u8>>>;

pub(super) fn format(
    io: &mut impl Io, options: &Options<'_>, columns: usize, title: &[u8], date: &[u8],
) -> Result<(), u32> {
    let plain = options.plain || options.length <= 10;
    let body = if plain { options.length } else { options.length - 10 };
    let stride = if options.double { 2 } else { 1 };
    let rows = (body / stride).max(1);
    let multiple = columns > 1;
    let width = options.width.unwrap_or(if options.separator.is_some() { 512 } else { 72 });
    let reserved = if multiple && options.merge {
        number_width(options.numbers)
    } else {
        0
    };
    let column_width = if multiple {
        let available = width.checked_sub(reserved + columns - 1).ok_or(EINVAL)?;
        let width = available / columns;
        let number = if options.merge { 0 } else { number_width(options.numbers) };
        if width <= number { return Err(EINVAL); }
        width
    } else {
        usize::MAX
    };
    let mut page = Page::new();
    let mut page_number = 1u64;
    let mut first_line = 1u64;
    let mut first_visible = true;
    loop {
        read_page(io, &mut page, rows, columns, options.merge)?;
        if page.is_empty() {
            return Ok(());
        }
        let count = if options.merge { page.len() / columns } else { page.len() };
        if page_number >= options.first_page {
            if options.pause_each || (first_visible && options.pause_first) {
                io.pause()?;
            }
            first_visible = false;
            if !plain {
                io.write(b"\n\n")?;
                write_spaces(io, options.offset)?;
                io.write(date)?;
                io.write(b" ")?;
                io.write(title)?;
                io.write(b" Page ")?;
                io.write(dcpu32_programs::io::number(page_number, &mut [0; 20]))?;
                io.write(b"\n\n\n")?;
            }
            let visible = if options.merge { count } else { count.div_ceil(columns) };
            for row in 0..visible {
                write_row(io, options, &page, columns, column_width, first_line, row)?;
                if options.double && (row + 1) * stride <= body {
                    io.write(b"\n")?;
                }
            }
            if options.form_feed && !plain {
                io.write(b"\x0c")?;
            } else if !plain {
                for _ in (visible * stride).min(body)..body + 5 {
                    io.write(b"\n")?;
                }
            }
        }
        first_line = first_line.checked_add(count as u64).ok_or(EOVERFLOW)?;
        page_number = page_number.checked_add(1).ok_or(EOVERFLOW)?;
    }
}

fn read_page(io: &mut impl Io, page: &mut Page, rows: usize, columns: usize, merge: bool) -> Result<(), u32> {
    page.clear();
    if merge {
        for _ in 0..rows {
            let start = page.len();
            page.try_reserve(columns).map_err(|_| ENOMEM)?;
            for stream in 0..columns {
                page.push(io.line(stream)?.map(copy).transpose()?);
            }
            if page[start..].iter().all(Option::is_none) {
                page.truncate(start);
                break;
            }
        }
    } else {
        let capacity = rows.checked_mul(columns).ok_or(EOVERFLOW)?;
        for _ in 0..capacity {
            let Some(line) = io.line(0)? else { break; };
            page.try_reserve(1).map_err(|_| ENOMEM)?;
            page.push(Some(copy(line)?));
        }
    }
    Ok(())
}

fn write_row(
    io: &mut impl Io, options: &Options<'_>, page: &Page, columns: usize, width: usize,
    first_line: u64, row: usize,
) -> Result<(), u32> {
    let mut output = Vec::new();
    spaces(&mut output, options.offset)?;
    let multiple = columns > 1;
    let input_tabs = options.input_tabs.or(multiple.then_some(Tabs::DEFAULT));
    let output_tabs = options.output_tabs.or(multiple.then_some(Tabs::DEFAULT));
    let index = |column| cell_index(page.len(), columns, options.across || options.merge, row, column);
    let last = (0..columns).rfind(|&col| page.get(index(col)).is_some_and(Option::is_some));
    if let Some(last) = last {
        if options.merge {
            append_number(&mut output, options.numbers, first_line + row as u64, multiple)?;
        }
        for col in 0..=last {
            let slot = index(col);
            let line = page.get(slot).and_then(Option::as_deref);
            let numbers = if options.merge { None } else { options.numbers };
            let mut used = number_width(numbers);
            if let Some(line) = line {
                append_number(&mut output, numbers, first_line + slot as u64, multiple)?;
                used += append_text(&mut output, line, input_tabs, width - used)?;
            }
            if col < last {
                if let Some(separator) = options.separator {
                    push(&mut output, separator)?;
                } else {
                    spaces(&mut output, width - used + 1)?;
                }
            }
        }
    }
    if let Some(tabs) = output_tabs {
        write_tabbed(io, &output, tabs)?;
    } else {
        io.write(&output)?;
    }
    io.write(b"\n")
}

fn cell_index(count: usize, columns: usize, across: bool, row: usize, column: usize) -> usize {
    if across {
        return row * columns + column;
    }
    let base = count / columns;
    let extra = count % columns;
    let height = base + usize::from(column < extra);
    if row >= height {
        return count;
    }
    column * base + column.min(extra) + row
}

fn number_width(numbers: Option<(u8, usize)>) -> usize {
    numbers.map_or(0, |(separator, digits)| {
        digits + if separator == b'\t' { Tabs::DEFAULT.advance(digits) } else { 1 }
    })
}

fn append_number(
    output: &mut Vec<u8>, numbers: Option<(u8, usize)>, number: u64, multiple: bool,
) -> Result<(), u32> {
    if let Some((separator, width)) = numbers {
        let mut buffer = [0; 20];
        let number = dcpu32_programs::io::number(number, &mut buffer);
        spaces(output, width.saturating_sub(number.len()))?;
        append(output, &number[number.len().saturating_sub(width)..])?;
        if multiple && separator == b'\t' {
            spaces(output, Tabs::DEFAULT.advance(width))?;
        } else {
            push(output, separator)?;
        }
    }
    Ok(())
}

fn append_text(
    output: &mut Vec<u8>, text: &[u8], tabs: Option<Tabs>, width: usize,
) -> Result<usize, u32> {
    let mut position = 0;
    for &byte in text {
        if let Some(tabs) = tabs.filter(|tabs| tabs.byte == byte || byte == b'\t') {
            let tabs = if tabs.byte == byte { tabs } else { Tabs::DEFAULT };
            let count = tabs.advance(position).min(width - position);
            spaces(output, count)?;
            position += count;
            if position == width { break; }
            continue;
        }
        let count = visual_width(byte, position);
        if count > width - position { break; }
        push(output, byte)?;
        position += count;
    }
    Ok(position)
}

fn visual_width(byte: u8, position: usize) -> usize {
    match byte {
        b'\t' => Tabs::DEFAULT.advance(position),
        b' '..=b'~' => 1,
        _ => 0,
    }
}

fn write_tabbed(io: &mut impl Io, mut row: &[u8], tabs: Tabs) -> Result<(), u32> {
    let mut position = 0;
    while !row.is_empty() {
        let end = row.iter().position(|&byte| byte == b' ').unwrap_or(row.len());
        let (prefix, rest) = row.split_at(end);
        io.write(prefix)?;
        for &byte in prefix {
            position += visual_width(byte, position);
        }
        let mut count = rest.iter().take_while(|&&byte| byte == b' ').count();
        row = &rest[count..];
        while count >= tabs.advance(position) {
            let advance = tabs.advance(position);
            io.write(&[tabs.byte])?;
            count -= advance;
            position += advance;
        }
        write_spaces(io, count)?;
        position += count;
    }
    Ok(())
}

fn write_spaces(io: &mut impl Io, mut count: usize) -> Result<(), u32> {
    let block = [b' '; 64];
    while count > 0 {
        let chunk = count.min(block.len());
        io.write(&block[..chunk])?;
        count -= chunk;
    }
    Ok(())
}

fn spaces(output: &mut Vec<u8>, count: usize) -> Result<(), u32> {
    output.try_reserve(count).map_err(|_| ENOMEM)?;
    output.resize(output.len() + count, b' ');
    Ok(())
}

fn copy(bytes: &[u8]) -> Result<Vec<u8>, u32> {
    let mut result = Vec::new();
    append(&mut result, bytes)?;
    Ok(result)
}

fn append(output: &mut Vec<u8>, bytes: &[u8]) -> Result<(), u32> {
    output.try_reserve(bytes.len()).map_err(|_| ENOMEM)?;
    output.extend_from_slice(bytes);
    Ok(())
}

fn push(output: &mut Vec<u8>, byte: u8) -> Result<(), u32> {
    append(output, &[byte])
}
