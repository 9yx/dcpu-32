#![no_std]
#![no_main]

#[path = "../bc/mod.rs"]
mod bc;

use bc::{Calculator, Error, Input, Output};
use dcpu32_programs::{
    io::{diagnostic, rewind_unread, write_all},
    startup::Startup,
};
use dcpu32_user::{EINTR, O_RDONLY, allocator::Allocator, close, isatty, open, read};

#[global_allocator]
static ALLOCATOR: Allocator = Allocator;

dcpu32_programs::entry!(run);

const NAME: &[u8] = b"bc";

fn run(start: &Startup<'_>) -> i32 {
    let mut operands = start.operands().peekable();
    let mut math_library = false;
    while let Some(&option) = operands.peek() {
        match option {
            b"-l" => math_library = true,
            b"--" => {
                operands.next();
                break;
            }
            option if option.len() > 1 && option.starts_with(b"-") => {
                diagnostic(NAME, option, b"unsupported option");
                return 2;
            }
            _ => break,
        }
        operands.next();
    }
    let mut calculator = if math_library { Calculator::with_math_library() } else { Calculator::default() };
    for path in operands {
        let fd = match open(path, O_RDONLY) {
            Ok(fd) => fd,
            Err(_) => {
                diagnostic(NAME, path, b"cannot open input");
                return 1;
            }
        };
        let result = process(fd, path, &mut calculator, false);
        let closed = close(fd);
        match result {
            Ok(true) if closed.is_ok() => return 0,
            Ok(false) if closed.is_ok() => (),
            _ => return 1,
        }
    }
    let interactive = isatty(0) == Ok(true) && isatty(1) == Ok(true);
    i32::from(process(0, b"", &mut calculator, interactive).is_err())
}

fn process(fd: i32, path: &[u8], calculator: &mut Calculator, interactive: bool) -> Result<bool, ()> {
    let mut input = Input::default();
    let mut bytes = [0; 1024];
    loop {
        let count = match read(fd, &mut bytes) {
            Ok(0) => {
                let statement = input.finish().map_err(|error| diagnostic(NAME, path, error.message()))?;
                return execute(calculator, statement, path, interactive);
            }
            Ok(count) => count,
            Err(EINTR) => continue,
            Err(_) => {
                diagnostic(NAME, path, b"cannot read input");
                return Err(());
            }
        };
        for (index, &byte) in bytes[..count].iter().enumerate() {
            if input.push(byte).map_err(|error| diagnostic(NAME, path, error.message()))? {
                if execute(calculator, input.take(), path, interactive)? {
                    rewind_unread(fd, count - index - 1)
                        .map_err(|_| diagnostic(NAME, path, b"cannot restore input position"))?;
                    return Ok(true);
                }
                input.clear();
            }
        }
    }
}

fn execute(calculator: &mut Calculator, statement: &[u8], path: &[u8], interactive: bool) -> Result<bool, ()> {
    let result = calculator.execute(statement, |output| {
        let written = match output {
            Output::Text(text) => write_all(1, text),
            Output::Number(number) => write_number(number.as_bytes()),
        };
        written.map_err(|_| Error::Output)
    });
    match result {
        Ok(quit) => Ok(quit),
        Err(error) => {
            diagnostic(NAME, path, error.message());
            if interactive && error != Error::Output { Ok(false) } else { Err(()) }
        }
    }
}

fn write_number(mut bytes: &[u8]) -> Result<(), u32> {
    while bytes.len() > 70 {
        write_all(1, &bytes[..69])?;
        write_all(1, b"\\\n")?;
        bytes = &bytes[69..];
    }
    write_all(1, bytes)?;
    write_all(1, b"\n")
}
