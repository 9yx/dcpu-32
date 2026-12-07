#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/lines.rs"]
mod lines;
#[path = "common/collation.rs"]
mod collation;
#[path = "common/display.rs"]
mod display;
#[path = "common/field_separator.rs"]
mod field_separator;
#[path = "sort/text_keys.rs"]
mod text_keys;

use alloc::{collections::BinaryHeap, string::String, vec::Vec};
use core::{cmp::Ordering, ops::Range};
use dcpu32_programs::{
    io::{diagnostic, input, number, write_all},
    sort::{Key, Modifiers, NumericSymbols, Order, TextKeyOrder, PATHNAME_ORDER_OPTION},
    startup::Startup,
};
use dcpu32_user::{
    close, fstat, ftruncate, open, open_mode, ENOMEM, O_CREAT, O_RDONLY, O_TRUNC, O_WRONLY,
    encoding::conversion::LocaleCodeset,
    ffi::{LC_NUMERIC, ctype_codeset, locale_name_from_environment, named_numeric_symbols},
    locale_data::collation::UnicodeOrder,
    stat::{S_IFMT, S_IFREG},
};
use lines::{for_each_line, BufferedOutput, LineReader};

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

const NAME: &[u8] = b"sort";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Sort,
    Merge,
    Check { quiet: bool },
}

struct Options<'a> {
    mode: Mode,
    output: Option<&'a [u8]>,
    modifiers: Modifiers,
    keys: Vec<Key>,
    separator: Option<&'a [u8]>,
    unique: bool,
}

impl<'a> Options<'a> {
    fn parse(args: &mut core::iter::Peekable<impl Iterator<Item = &'a [u8]>>) -> Option<Self> {
        let mut options = Self {
            mode: Mode::Sort,
            output: None,
            modifiers: Modifiers::default(),
            keys: Vec::new(),
            separator: None,
            unique: false,
        };
        while let Some(arg) = args.next_if(|arg| arg.len() > 1 && arg[0] == b'-') {
            if arg == b"--" {
                break;
            }
            let mut flags = &arg[1..];
            while let Some((&flag, rest)) = flags.split_first() {
                flags = rest;
                match flag {
                    b'm' | b'c' | b'C' => {
                        let mode = if flag == b'm' { Mode::Merge } else { Mode::Check { quiet: flag == b'C' } };
                        if options.mode != Mode::Sort && options.mode != mode {
                            return None;
                        }
                        options.mode = mode;
                    }
                    b'u' => options.unique = true,
                    b'o' | b't' | b'k' => {
                        let value = if rest.is_empty() { args.next()? } else { rest };
                        match flag {
                            b'o' => options.output = Some(value),
                            b't' if field_separator::is_character(value) => options.separator = Some(value),
                            b'k' => {
                                options.keys.try_reserve(1).ok()?;
                                options.keys.push(Key::parse(value)?);
                            }
                            _ => return None,
                        }
                        break;
                    }
                    _ if options.modifiers.add(flag) => (),
                    _ => return None,
                }
            }
        }
        Some(options)
    }
}

fn pathname_order<'a>(paths: impl Iterator<Item = &'a [u8]>, codeset: LocaleCodeset, order: UnicodeOrder) -> i32 {
    use dcpu32_user::wordexp::MAX_WORDS;

    let mut names = [&[][..]; MAX_WORDS];
    let mut indices = [0; MAX_WORDS];
    let mut count = 0;
    for path in paths {
        let Some(name) = names.get_mut(count) else { return 2; };
        *name = path;
        indices[count] = count as u8;
        count += 1;
    }
    let collator = collation::unicode_collator(order);
    indices[..count].sort_unstable_by(|&left, &right| {
        let left = names[usize::from(left)];
        let right = names[usize::from(right)];
        collator.compare(codeset.collation_utf8(left, &mut String::new()),
                        codeset.collation_utf8(right, &mut String::new())).then_with(|| left.cmp(right))
    });
    if write_all(1, &indices[..count]).is_ok() { 0 } else { 2 }
}

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    if args.next_if_eq(&PATHNAME_ORDER_OPTION).is_some() {
        let codeset = start.environment_value(c"DCPU32_PATHNAME_CODESET")
            .and_then(|name| LocaleCodeset::named(name.to_bytes())).unwrap_or(LocaleCodeset::UTF8);
        let order = if start.environment_value(c"DCPU32_PATHNAME_ROOT").is_some() {
            UnicodeOrder::Root
        } else {
            UnicodeOrder::Russian
        };
        return pathname_order(args, codeset, order);
    }
    let Some(options) = Options::parse(&mut args) else { return usage() };
    let default = args.peek().is_none();
    let mut inputs = args.chain(default.then_some(b"-".as_slice()));
    let collate = collation::from_environment(start);
    let needs_text = options.modifiers.text().is_some() || options.keys.iter().any(Key::uses_text);
    let decoder = (!options.keys.is_empty() || options.modifiers.uses_locale_blanks() || needs_text)
        .then(|| display::from_environment(false, true));
    let decode = |bytes: &[u8]| decoder.as_ref().and_then(|decode| decode(bytes));
    let mut numeric = NumericSymbols::POSIX;
    if options.modifiers.numeric() || options.keys.iter().any(Key::uses_numeric) {
        if let Some((radix, thousands)) = locale_name_from_environment(LC_NUMERIC, |name| start.environment_value(name))
            .and_then(|name| named_numeric_symbols(name).ok())
        {
            numeric = NumericSymbols { radix, thousands };
        }
    }
    let text = needs_text.then(|| text_keys::TextKeys::new(&collate));
    let order = Order {
        modifiers: options.modifiers,
        separator: options.separator,
        keys: &options.keys,
        unique: options.unique,
        collate: &collate,
        codeset: ctype_codeset(),
        decode: &decode,
        numeric,
        text: text.as_ref().map(|text| text as &dyn TextKeyOrder),
    };

    let result = match options.mode {
        Mode::Check { quiet } => {
            let path = inputs.next().unwrap();
            if options.output.is_some() || inputs.next().is_some() {
                return usage();
            }
            match input(path, |fd| check(fd, &order)) {
                Ok(Some(line)) => {
                    if !quiet {
                        let _ = write_all(2, b"sort: ");
                        let _ = write_all(2, path);
                        let _ = write_all(2, b": disorder or duplicate key at line ");
                        let _ = write_all(2, number(line, &mut [0; 20]));
                        let _ = write_all(2, b"\n");
                    }
                    return 1;
                }
                Ok(None) => return 0,
                Err(errno) => Err((path, errno)),
            }
        }
        Mode::Sort => sort(inputs, &order, options.output),
        Mode::Merge => merge(inputs, &order, options.output),
    };
    match result {
        Ok(()) => 0,
        Err((file, errno)) => {
            let message = if errno == ENOMEM { b"out of memory".as_slice() } else { b"cannot process file" };
            diagnostic(NAME, file, message);
            2
        }
    }
}

fn usage() -> i32 {
    diagnostic(NAME, b"", b"usage: sort [-m|-c|-C] [-bdfinru] [-k key] [-t char] [-o output] [file ...]");
    2
}

fn check(fd: i32, order: &Order<'_>) -> Result<Option<u64>, u32> {
    let mut reader = LineReader::new();
    let mut previous = Vec::new();
    let mut number = 0;
    while let Some(line) = reader.next(fd)? {
        order.reserve_text(line.len())?;
        let comparison = order.compare(&previous, line);
        if number != 0 && (comparison == Ordering::Greater || (order.unique && comparison == Ordering::Equal)) {
            return Ok(Some(number + 1));
        }
        replace(&mut previous, line)?;
        number += 1;
    }
    Ok(None)
}

type FileResult<'a> = Result<(), (&'a [u8], u32)>;

fn sort<'a>(inputs: impl Iterator<Item = &'a [u8]>, order: &Order<'_>, output: Option<&'a [u8]>) -> FileResult<'a> {
    let mut text = Vec::new();
    let mut rows: Vec<Range<usize>> = Vec::new();
    for path in inputs {
        input(path, |fd| for_each_line(fd, |line| {
            order.reserve_text(line.len())?;
            let start = text.len();
            append(&mut text, line)?;
            rows.try_reserve(1).map_err(|_| ENOMEM)?;
            rows.push(start..text.len());
            Ok(())
        })).map_err(|errno| (path, errno))?;
    }
    rows.sort_unstable_by(|left, right| order.compare(&text[left.clone()], &text[right.clone()]));
    with_output(output, O_TRUNC, |fd| {
        let mut out = BufferedOutput::new(fd);
        let mut previous: Option<&[u8]> = None;
        for row in rows {
            let line = &text[row];
            if order.unique && previous.is_some_and(|last| order.compare(last, line).is_eq()) {
                continue;
            }
            out.append(line)?;
            out.append(b"\n")?;
            previous = Some(line);
        }
        out.flush()
    })
}

struct Source {
    fd: i32,
    owned: bool,
    reader: LineReader,
}

impl Drop for Source {
    fn drop(&mut self) {
        if self.owned {
            let _ = close(self.fd);
        }
    }
}

struct Head<'a, 'key> {
    index: usize,
    line: Vec<u8>,
    order: &'a Order<'key>,
}

impl PartialEq for Head<'_, '_> {
    fn eq(&self, other: &Self) -> bool { self.cmp(other).is_eq() }
}

impl Eq for Head<'_, '_> {}

impl PartialOrd for Head<'_, '_> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> { Some(self.cmp(other)) }
}

impl Ord for Head<'_, '_> {
    fn cmp(&self, other: &Self) -> Ordering {
        self.order.compare(&other.line, &self.line).then_with(|| other.index.cmp(&self.index))
    }
}

fn merge<'a>(paths: impl Iterator<Item = &'a [u8]>, order: &Order<'_>, output: Option<&'a [u8]>) -> FileResult<'a> {
    let mut sources = Vec::new();
    let mut heap = BinaryHeap::new();
    let mut stdin = false;
    for path in paths {
        let owned = path != b"-";
        if !owned && core::mem::replace(&mut stdin, true) {
            continue;
        }
        sources.try_reserve(1).map_err(|_| (path, ENOMEM))?;
        heap.try_reserve(1).map_err(|_| (path, ENOMEM))?;
        let fd = if owned { open(path, O_RDONLY).map_err(|errno| (path, errno))? } else { 0 };
        let mut source = Source { fd, owned, reader: LineReader::new() };
        let index = sources.len();
        if let Some(line) = source.reader.next(fd).map_err(|errno| (path, errno))? {
            order.reserve_text(line.len()).map_err(|errno| (path, errno))?;
            let mut head = Head { index, line: Vec::new(), order };
            append(&mut head.line, line).map_err(|errno| (path, errno))?;
            heap.push(head);
        }
        sources.push((path, source));
    }

    with_output_result(output, 0, |fd| {
        let object = output.unwrap_or(b"-");
        let mut alias = false;
        let mut regular = false;
        if output.is_some() {
            let target = fstat(fd).map_err(|errno| (object, errno))?;
            regular = target.st_mode & S_IFMT == S_IFREG;
            if regular {
                for (path, source) in &sources {
                    let info = fstat(source.fd).map_err(|errno| (*path, errno))?;
                    alias |= (target.st_dev, target.st_ino) == (info.st_dev, info.st_ino);
                }
            }
        }
        // Keep the opened destination stable while consuming an aliased input.
        let mut pending = Vec::new();
        if regular && !alias {
            ftruncate(fd, 0).map_err(|errno| (object, errno))?;
        }
        let mut out = BufferedOutput::new(fd);
        let mut previous = Vec::new();
        let mut first = true;
        while let Some(mut head) = heap.pop() {
            if !order.unique || first || !order.compare(&previous, &head.line).is_eq() {
                let emit = if alias {
                    append(&mut pending, &head.line).and_then(|()| append(&mut pending, b"\n"))
                } else {
                    out.append(&head.line).and_then(|()| out.append(b"\n"))
                };
                emit.map_err(|errno| (object, errno))?;
                if order.unique {
                    replace(&mut previous, &head.line).map_err(|errno| (object, errno))?;
                }
                first = false;
            }
            let (path, source) = &mut sources[head.index];
            if let Some(line) = source.reader.next(source.fd).map_err(|errno| (*path, errno))? {
                order.reserve_text(line.len()).map_err(|errno| (*path, errno))?;
                replace(&mut head.line, line).map_err(|errno| (*path, errno))?;
                heap.push(head);
            }
        }
        if alias {
            ftruncate(fd, 0).and_then(|()| write_all(fd, &pending))
        } else {
            out.flush()
        }.map_err(|errno| (object, errno))
    })
}

fn with_output<'a>(
    path: Option<&'a [u8]>, flags: u32, work: impl FnOnce(i32) -> Result<(), u32>,
) -> FileResult<'a> {
    with_output_result(path, flags, |fd| work(fd).map_err(|errno| (path.unwrap_or(b"-"), errno)))
}

fn with_output_result<'a>(
    path: Option<&'a [u8]>, flags: u32, work: impl FnOnce(i32) -> FileResult<'a>,
) -> FileResult<'a> {
    let Some(path) = path else { return work(1) };
    let fd = open_mode(path, O_WRONLY | O_CREAT | flags, 0o666).map_err(|errno| (path, errno))?;
    let result = work(fd);
    let closed = close(fd).map_err(|errno| (path, errno));
    result.and(closed)
}

fn replace(destination: &mut Vec<u8>, bytes: &[u8]) -> Result<(), u32> {
    destination.clear();
    append(destination, bytes)
}

fn append(destination: &mut Vec<u8>, bytes: &[u8]) -> Result<(), u32> {
    destination.try_reserve(bytes.len()).map_err(|_| ENOMEM)?;
    destination.extend_from_slice(bytes);
    Ok(())
}
