#![no_std]
#![no_main]

use dcpu32_programs::{
    io::{diagnostic, number, write_all},
    startup::Startup,
    tabs::terminal_positions,
};
use dcpu32_user::{tcgetwinsize, termios::WinSize};

dcpu32_programs::entry!(run; allocator);

enum Stops<'a> {
    Every(usize),
    List(&'a [u8]),
}

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut kind = start.environment()
        .find_map(|value| value.strip_prefix(b"TERM="))
        .filter(|value| !value.is_empty())
        .unwrap_or(b"vt510");
    let mut stops = None;
    while let Some(option) = args.next_if(|arg| arg.starts_with(b"-")) {
        if option == b"--" {
            break;
        }
        if let Some(value) = option.strip_prefix(b"-T") {
            kind = if !value.is_empty() {
                value
            } else if let Some(value) = args.next() {
                value
            } else {
                return usage();
            };
        } else {
            if stops.is_some() {
                return usage();
            }
            stops = match option {
                [b'-', digit] if digit.is_ascii_digit() => Some(Stops::Every(usize::from(digit - b'0'))),
                b"-a" => Some(Stops::List(b"1,10,16,36,72")),
                b"-a2" => Some(Stops::List(b"1,10,16,40,72")),
                b"-c" => Some(Stops::List(b"1,8,12,16,20,55")),
                b"-c2" => Some(Stops::List(b"1,6,10,14,49")),
                b"-c3" => Some(Stops::List(b"1,6,10,14,18,22,26,30,34,38,42,46,50,54,58,62,67")),
                b"-f" => Some(Stops::List(b"1,7,11,15,19,23")),
                b"-p" => Some(Stops::List(b"1,5,9,13,17,21,25,29,33,37,41,45,49,53,57,61")),
                b"-s" => Some(Stops::List(b"1,10,55")),
                b"-u" => Some(Stops::List(b"1,12,20,44")),
                _ => return usage(),
            };
        }
    }
    if let Some(list) = args.next() {
        if stops.is_some() || args.next().is_some() {
            return usage();
        }
        stops = Some(Stops::List(list));
    }

    if !matches!(kind, b"vt510" | b"xterm" | b"xterm-256color") {
        return error(kind, b"unsupported terminal type");
    }
    let Ok(size) = tcgetwinsize(1) else {
        return error(b"", b"standard output is not a terminal");
    };
    let columns = usize::from(if size.ws_col == 0 { WinSize::INITIAL.ws_col } else { size.ws_col });
    let stops = stops.unwrap_or(Stops::Every(8));
    if let Stops::List(list) = stops {
        let mut positions = terminal_positions(list).peekable();
        if positions.peek().is_none() || positions.any(|position| !position.is_some_and(|p| p < columns)) {
            return error(list, b"invalid tab positions for terminal width");
        }
    }
    match configure(stops, columns) {
        Ok(()) => 0,
        Err(_) => error(b"", b"cannot set terminal tab stops"),
    }
}

fn configure(stops: Stops<'_>, columns: usize) -> Result<(), u32> {
    write_all(1, b"\x1b[3g")?;
    if let Stops::Every(0) = stops {
        return Ok(());
    }
    // DECSC also saves origin mode. Address stops from the page edge.
    write_all(1, b"\x1b7\x1b[?6l")?;
    let result = match stops {
        Stops::Every(width) => (width..columns).step_by(width).try_for_each(set_stop),
        Stops::List(list) => terminal_positions(list).flatten().try_for_each(set_stop),
    };
    let restored = write_all(1, b"\x1b8");
    result.and(restored)
}

fn set_stop(position: usize) -> Result<(), u32> {
    let mut digits = [0; 20];
    let column = number((position + 1) as u64, &mut digits);
    let mut sequence = *b"\x1b[00000G\x1bH";
    let end = 2 + column.len();
    sequence[2..end].copy_from_slice(column);
    sequence[end..end + 3].copy_from_slice(b"G\x1bH");
    write_all(1, &sequence[..end + 3])
}

fn usage() -> i32 {
    error(b"", b"usage: tabs [-T type] [-0..-9 | -a|-a2|-c|-c2|-c3|-f|-p|-s|-u | list]")
}

fn error(object: &[u8], message: &[u8]) -> i32 {
    diagnostic(b"tabs", object, message);
    1
}
