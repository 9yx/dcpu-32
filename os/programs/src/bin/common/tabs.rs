use alloc::vec::Vec;
use core::num::NonZeroUsize;

use dcpu32_programs::{
    io::{diagnostic, input},
    startup::Startup,
    tabs::{TabStops, expand_line, tab_positions, unexpand_line},
};
use super::lines::{BufferedOutput, LineReader};

#[path = "display.rs"]
mod display;

pub fn run(start: &Startup<'_>, compress: bool) -> i32 {
    let name = if compress { b"unexpand".as_slice() } else { b"expand" };
    let mut args = start.operands().peekable();
    let mut positions = Vec::new();
    let mut all = false;
    while let Some(option) = args.next_if(|word| word.len() > 1 && word[0] == b'-') {
        if option == b"--" {
            break;
        }
        let mut flags = &option[1..];
        while let Some((&flag, rest)) = flags.split_first() {
            flags = rest;
            match flag {
                b'a' if compress => all = true,
                b't' => {
                    let list = if rest.is_empty() { args.next().unwrap_or(b"") } else { rest };
                    let Some(parsed) = parse_list(list) else {
                        diagnostic(name, list, b"invalid or oversized tab list");
                        return 1;
                    };
                    positions = parsed;
                    all = true;
                    break;
                }
                _ => {
                    diagnostic(name, option, b"unknown option");
                    return 1;
                }
            }
        }
    }

    let stops = TabStops::from_positions(&positions).unwrap_or_default();
    let decode = display::from_environment(true, compress);
    let default = args.peek().is_none();
    let mut output = BufferedOutput::new(1);
    let mut output_failed = false;
    let mut failed = false;
    for path in args.chain(default.then_some(b"-".as_slice())) {
        let mut emit = |bytes: &[u8]| output.append(bytes).inspect_err(|_| output_failed = true);
        let result = input(path, |fd| {
            let mut reader = LineReader::new();
            while let Some((line, terminated)) = reader.next_record(fd)? {
                if compress {
                    unexpand_line(line, &stops, all, &decode, &mut emit)?;
                } else {
                    expand_line(line, &stops, &decode, &mut emit)?;
                }
                if terminated {
                    emit(b"\n")?;
                }
            }
            Ok(())
        });
        if output_failed {
            diagnostic(name, b"", b"cannot write output");
            return 1;
        }
        if result.is_err() {
            diagnostic(name, path, b"cannot process input");
            failed = true;
        }
    }
    if output.flush().is_err() {
        diagnostic(name, b"", b"cannot write output");
        return 1;
    }
    i32::from(failed)
}


fn parse_list(list: &[u8]) -> Option<Vec<NonZeroUsize>> {
    let mut positions = Vec::new();
    for position in tab_positions(list) {
        positions.try_reserve(1).ok()?;
        positions.push(position?);
    }
    TabStops::from_positions(&positions)?;
    Some(positions)
}
