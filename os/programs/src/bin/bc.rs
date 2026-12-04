#![no_std]
#![no_main]

use dcpu32_programs::{
    bc::{Calculator, Input, Output},
    io::{diagnostic, write_all},
    startup::Startup,
};
use dcpu32_user::{EINTR, O_RDONLY, allocator::Allocator, close, isatty, open, read};

#[global_allocator]
static ALLOCATOR: Allocator = Allocator;

dcpu32_programs::entry!(run);

const NAME: &[u8] = b"bc";

fn run(start: &Startup<'_>) -> i32 {
    let mut operands = start.operands().peekable();
    if operands.next_if_eq(&b"--".as_slice()).is_none()
        && operands.peek().is_some_and(|arg| arg.starts_with(b"-") && arg.len() > 1)
    {
        diagnostic(NAME, operands.next().unwrap(), b"unsupported option");
        return 2;
    }
    let mut calculator = Calculator::default();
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
        for &byte in &bytes[..count] {
            if input.push(byte).map_err(|error| diagnostic(NAME, path, error.message()))? {
                if execute(calculator, input.take(), path, interactive)? {
                    return Ok(true);
                }
                input.clear();
            }
        }
    }
}

fn execute(calculator: &mut Calculator, statement: &[u8], path: &[u8], interactive: bool) -> Result<bool, ()> {
    let result = match calculator.execute(statement) {
        Ok(Output::None) => return Ok(false),
        Ok(Output::Quit) => return Ok(true),
        Ok(Output::Text(text)) => write_all(1, text),
        Ok(Output::Number(number)) => write_number(number.as_bytes()),
        Err(error) => {
            diagnostic(NAME, path, error.message());
            return if interactive { Ok(false) } else { Err(()) };
        }
    };
    result.map(|()| false).map_err(|_| diagnostic(NAME, b"", b"cannot write result"))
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
