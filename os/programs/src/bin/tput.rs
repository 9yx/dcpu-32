#![no_std]
#![no_main]

use dcpu32_programs::{io::{diagnostic, write_all}, startup::Startup};
use dcpu32_user::curses::terminfo::Terminal;

dcpu32_programs::entry!(run; allocator);

#[cfg(target_arch = "dcpu32")]
const DEFAULT_TERM: &[u8] = b"vt510";
#[cfg(target_arch = "aarch64")]
const DEFAULT_TERM: &[u8] = b"tablet";
const NAME: &[u8] = b"tput";

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut kind = start.environment()
        .find_map(|value| value.strip_prefix(b"TERM="))
        .filter(|value| !value.is_empty())
        .unwrap_or(DEFAULT_TERM);
    while let Some(option) = args.next_if(|arg| arg.len() > 1 && arg.starts_with(b"-")) {
        if option == b"--" {
            break;
        }
        let Some(value) = option.strip_prefix(b"-T") else { return usage() };
        kind = if value.is_empty() {
            let Some(value) = args.next() else { return usage() };
            value
        } else {
            value
        };
    }
    if args.peek().is_none() {
        return usage();
    }
    #[cfg(target_arch = "aarch64")]
    let terminal = Terminal::open(kind);
    #[cfg(target_arch = "dcpu32")]
    let terminal = Terminal::open(kind, 1, |key| {
        start.environment().find_map(|entry| {
            let split = entry.iter().position(|&byte| byte == b'=')?;
            (&entry[..split] == key.to_bytes()).then_some(&entry[split + 1..])
        })
    });
    let Ok(terminal) = terminal else {
        diagnostic(NAME, kind, b"unknown terminal type");
        return 3;
    };
    let mut status = 0;
    for operand in args {
        let result = match operand {
            b"clear" => {
                let lines = dcpu32_user::tcgetwinsize(1).map_or(1, |size| u32::from(size.ws_row));
                terminal.emit(b"clear", lines, |bytes| write_all(1, bytes))
            }
            b"init" => initialize(&terminal, false),
            b"reset" => initialize(&terminal, true),
            _ => {
                diagnostic(NAME, operand, b"invalid operand");
                status = 4;
                continue;
            }
        };
        if result.is_err() {
            diagnostic(NAME, b"", b"cannot write standard output");
            return 5;
        }
    }
    status
}

fn initialize(terminal: &Terminal, reset: bool) -> Result<(), u32> {
    for (init, reset_code) in [(b"is1", b"rs1"), (b"is2", b"rs2"), (b"is3", b"rs3")] {
        let code = if reset && terminal.capability(reset_code).is_some() { reset_code } else { init };
        terminal.emit(code, 1, |bytes| write_all(1, bytes))?;
    }
    Ok(())
}

fn usage() -> i32 {
    diagnostic(NAME, b"", b"usage: tput [-T type] clear|init|reset ...");
    2
}
