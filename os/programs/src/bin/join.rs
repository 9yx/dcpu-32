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

use alloc::vec::Vec;
use core::cmp::Ordering;
use dcpu32_programs::{
    comm::Column,
    io::{diagnostic, input},
    join::{Field, Layout, field_index, projection_fields},
    startup::Startup,
};
use dcpu32_user::{EBADF, ENOMEM};
use lines::{BufferedOutput, LineReader};

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut keys = [0; 2];
    let mut separator = None;
    let mut projection = Vec::new();
    let mut empty = b"".as_slice();
    let mut pairs = true;
    let mut unmatched = [false; 2];
    let mut decoder = None;
    while let Some(option) = args.next_if(|word| word.len() > 1 && word[0] == b'-') {
        if option == b"--" {
            break;
        }
        let [_, flag, rest @ ..] = option else { return usage() };
        let Some(value) = (if rest.is_empty() { args.next() } else { Some(rest) }) else {
            return usage();
        };
        match flag {
            b'1' | b'2' => {
                let Some(index) = field_index(value) else { return usage() };
                keys[usize::from(*flag - b'1')] = index;
            }
            b'a' | b'v' => {
                let side = match value {
                    b"1" => 0,
                    b"2" => 1,
                    _ => return usage(),
                };
                unmatched[side] = true;
                pairs &= *flag != b'v';
            }
            b'e' => empty = value,
            b't' if field_separator::is_character(value) => separator = Some(value),
            b'o' => {
                let previous = projection.len();
                let decode = decoder.get_or_insert_with(|| display::from_environment(false, true));
                for token in projection_fields(value, decode) {
                    let Some(field) = Field::parse(token) else { return usage() };
                    if projection.try_reserve(1).is_err() {
                        diagnostic(b"join", b"", b"cannot store field list");
                        return 1;
                    }
                    projection.push(field);
                }
                if previous == projection.len() {
                    return usage();
                }
            }
            _ => return usage(),
        }
    }
    let (Some(left), Some(right), None) = (args.next(), args.next(), args.next()) else {
        return usage();
    };
    if left == b"-" && right == b"-" {
        return usage();
    }

    if separator.is_none() {
        decoder.get_or_insert_with(|| display::from_environment(false, true));
    }
    let decode = |bytes: &[u8]| decoder.as_ref().and_then(|decode| decode(bytes));
    let layout = Layout { separator, keys, projection: &projection, empty, decode: &decode };
    let collate = collation::from_environment(start);
    let result = input(left, |left| input(right, |right| {
        if left == right {
            return Err(EBADF);
        }
        merge(left, right, &layout, pairs, unmatched, &collate)
    }));
    if result.is_err() {
        diagnostic(b"join", b"", b"cannot join inputs or write output");
        return 1;
    }
    0
}

fn usage() -> i32 {
    diagnostic(b"join", b"", b"usage: join [-a file|-v file] [-e string] [-o list] [-t char] [-1 field] [-2 field] file1 file2");
    1
}

#[derive(Default)]
struct Group {
    bytes: Vec<u8>,
    ends: Vec<usize>,
}

impl Group {
    fn clear(&mut self) {
        self.bytes.clear();
        self.ends.clear();
    }

    fn push(&mut self, line: &[u8]) -> Result<(), u32> {
        self.bytes.try_reserve(line.len()).map_err(|_| ENOMEM)?;
        self.ends.try_reserve(1).map_err(|_| ENOMEM)?;
        self.bytes.extend_from_slice(line);
        self.ends.push(self.bytes.len());
        Ok(())
    }

    fn rows(&self) -> impl Iterator<Item = &[u8]> {
        self.ends.iter().scan(0, |start, &end| {
            let from = core::mem::replace(start, end);
            Some(&self.bytes[from..end])
        })
    }
}

fn merge(
    left: i32, right: i32, layout: &Layout<'_>, pairs: bool, unmatched: [bool; 2],
    collate: &impl Fn(&[u8], &[u8]) -> Ordering,
) -> Result<(), u32> {
    let mut left_reader = LineReader::new();
    let mut right_reader = LineReader::new();
    let mut output = BufferedOutput::new(1);
    let mut emit = |bytes: &[u8]| output.append(bytes);
    let mut a = left_reader.next(left)?;
    let mut b = right_reader.next(right)?;
    let mut key = Vec::new();
    let mut group = Group::default();
    while let Some((column, selected)) = Column::next_by(
        a.map(|row| layout.key(0, row)), b.map(|row| layout.key(1, row)), collate,
    ) {
        match column {
            Column::Left => {
                if unmatched[0] {
                    layout.write_row([a, None], &mut emit)?;
                }
                a = left_reader.next(left)?;
            }
            Column::Right => {
                if unmatched[1] {
                    layout.write_row([None, b], &mut emit)?;
                }
                b = right_reader.next(right)?;
            }
            Column::Both => {
                key.clear();
                key.try_reserve(selected.len()).map_err(|_| ENOMEM)?;
                key.extend_from_slice(selected);
                group.clear();
                while let Some(row) = b.filter(|row| collate(layout.key(1, row), &key).is_eq()) {
                    if pairs {
                        group.push(row)?;
                    }
                    b = right_reader.next(right)?;
                }
                while let Some(row) = a.filter(|row| collate(layout.key(0, row), &key).is_eq()) {
                    for other in group.rows() {
                        layout.write_row([Some(row), Some(other)], &mut emit)?;
                    }
                    a = left_reader.next(left)?;
                }
            }
        }
    }
    output.flush()
}
