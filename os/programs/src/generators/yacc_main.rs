#![no_std]
#![no_main]
extern crate alloc;
mod guest;
use alloc::format;
use dcpu32_programs::{
    generators::{yacc, Result},
    startup::Startup,
};
dcpu32_programs::entry!(run; allocator);
fn run(start: &Startup<'_>) -> i32 {
    guest::status(b"yacc", generate(start))
}
const USAGE: &str = "usage: yacc [-dltv] [-b file_prefix] [-p symbol_prefix] file";
fn generate(start: &Startup<'_>) -> Result<()> {
    let mut args = start.operands().peekable();
    let (mut header, mut debug, mut report) = (false, false, false);
    let (mut file, mut prefix) = ("y", "yy");
    while let Some(opt) = args.next_if(|o| o.starts_with(b"-") && o.len() > 1) {
        if opt == b"--" {
            break;
        }
        let mut flags = &opt[1..];
        while let Some((&c, tail)) = flags.split_first() {
            flags = tail;
            match c {
                b'd' => header = true,
                b'l' => (),
                b't' => debug = true,
                b'v' => report = true,
                b'b' | b'p' => {
                    let val = if tail.is_empty() {
                        args.next().ok_or(USAGE)?
                    } else {
                        tail
                    };
                    let val = core::str::from_utf8(val).map_err(|_| USAGE)?;
                    if val.is_empty() {
                        return Err(USAGE);
                    }
                    if c == b'b' {
                        file = val;
                    } else {
                        prefix = val;
                    }
                    break;
                }
                _ => return Err(USAGE),
            }
        }
    }
    let path = args.next().ok_or(USAGE)?;
    if args.next().is_some() {
        return Err(USAGE);
    }
    let result = yacc::generate(&guest::source(path)?, prefix, debug)?;
    if header {
        guest::save(&format!("{file}.tab.h"), &result.header)?;
    }
    if report {
        guest::save(&format!("{file}.output"), &result.report)?;
    }
    guest::save(&format!("{file}.tab.c"), &result.source)
}
