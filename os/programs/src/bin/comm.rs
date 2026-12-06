#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/lines.rs"]
mod lines;
#[path = "common/collation.rs"]
mod collation;

use dcpu32_programs::{
    comm::Column,
    io::{diagnostic, input},
    sort::{compare_lines, Collate},
    startup::Startup,
};
use dcpu32_user::EBADF;
use lines::{BufferedOutput, LineReader};

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut visible = [true; 3];
    while let Some(option) = args.next_if(|word| word.len() > 1 && word[0] == b'-') {
        if option == b"--" {
            break;
        }
        for &flag in &option[1..] {
            match flag {
                b'1'..=b'3' => visible[usize::from(flag - b'1')] = false,
                _ => return usage(),
            }
        }
    }
    let (Some(left), Some(right), None) = (args.next(), args.next(), args.next()) else {
        return usage();
    };
    if left == b"-" && right == b"-" {
        return usage();
    }

    let collate = collation::from_environment(start);
    let result = input(left, |left| input(right, |right| {
        // With stdin closed, opening the first pathname can reuse fd 0.
        if left == right {
            return Err(EBADF);
        }
        merge(left, right, visible, &collate)
    }));
    if result.is_err() {
        diagnostic(b"comm", b"", b"cannot compare inputs or write output");
        return 1;
    }
    0
}

fn merge(left: i32, right: i32, visible: [bool; 3], collate: &Collate<'_>) -> Result<(), u32> {
    let mut left_reader = LineReader::new();
    let mut right_reader = LineReader::new();
    let mut output = BufferedOutput::new(1);
    let mut a = left_reader.next(left)?;
    let mut b = right_reader.next(right)?;
    let prefixes = [Column::Left, Column::Right, Column::Both].map(|column| column.prefix(visible));
    while let Some((column, line)) = Column::next_by(a, b, |left, right| compare_lines(left, right, collate)) {
        if let Some(prefix) = prefixes[column as usize] {
            output.append(prefix)?;
            output.append(line)?;
            output.append(b"\n")?;
        }
        if column != Column::Right {
            a = left_reader.next(left)?;
        }
        if column != Column::Left {
            b = right_reader.next(right)?;
        }
    }
    output.flush()
}

fn usage() -> i32 {
    diagnostic(b"comm", b"", b"usage: comm [-123] file1 file2");
    1
}
