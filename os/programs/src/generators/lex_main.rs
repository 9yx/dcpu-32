#![no_std]
#![no_main]
extern crate alloc;
mod guest;
use dcpu32_programs::{
    generators::{lex, Result},
    io::write_all,
    startup::Startup,
};
dcpu32_programs::entry!(run; allocator);

fn run(start: &Startup<'_>) -> i32 {
    guest::status(b"lex", generate(start))
}
fn generate(start: &Startup<'_>) -> Result<()> {
    let mut args = start.operands().peekable();
    let mut stdout = false;
    while let Some(opt) = args.next_if(|o| o.starts_with(b"-") && o.len() > 1) {
        if opt == b"--" {
            break;
        }
        for c in &opt[1..] {
            match c {
                b't' => stdout = true,
                b'n' => (),
                _ => return Err("usage: lex [-nt] [file]"),
            }
        }
    }
    let path = args.next().unwrap_or(b"-");
    if args.next().is_some() {
        return Err("expected one specification");
    }
    let code = lex::generate(&guest::source(path)?)?;
    if stdout {
        write_all(1, code.as_bytes()).map_err(|_| "cannot write stdout")
    } else {
        guest::save("lex.yy.c", &code)
    }
}
