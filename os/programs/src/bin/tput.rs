#![no_std]
#![no_main]

use dcpu32_programs::{io::{diagnostic, write_all}, startup::Startup};

dcpu32_programs::entry!(run);

const NAME: &[u8] = b"tput";
const CLEAR: &[u8] = b"\x1b[H\x1b[2J";
const INIT: &[u8] = b"\x1b[!p\x1b[?7h";
const RESET: &[u8] = b"\x1b[!p\x1b[?7h\x1b[H\x1b[2J";

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut kind = start.environment()
        .find_map(|value| value.strip_prefix(b"TERM="))
        .filter(|value| !value.is_empty())
        .unwrap_or(b"vt510");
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
    let supported = match kind {
        b"vt510" | b"xterm" | b"xterm-256color" => true,
        b"dumb" => false,
        _ => {
            diagnostic(NAME, kind, b"unknown terminal type");
            return 3;
        }
    };
    let mut status = 0;
    for operand in args {
        let sequence = match operand {
            b"clear" => CLEAR,
            b"init" => INIT,
            b"reset" => RESET,
            _ => {
                diagnostic(NAME, operand, b"invalid operand");
                status = 4;
                continue;
            }
        };
        if supported && write_all(1, sequence).is_err() {
            diagnostic(NAME, b"", b"cannot write standard output");
            return 5;
        }
    }
    status
}

fn usage() -> i32 {
    diagnostic(NAME, b"", b"usage: tput [-T type] clear|init|reset ...");
    2
}
