#![no_std]
#![no_main]

use dcpu32_programs::{io::{diagnostic, number, write_all}, startup::Startup};
use dcpu32_user::{config, EINVAL};

dcpu32_programs::entry!(run; allocator);

const PROFILE: &[u8] = b"DCPU32_ILP32_OFFBIG";

enum Value {
    Number(i32),
    Text(&'static [u8]),
    Undefined,
}

fn numeric(value: Option<i32>) -> Value {
    value.map_or(Value::Undefined, Value::Number)
}

fn system_value(name: &[u8]) -> Result<Value, u32> {
    if name.starts_with(b"_") || name.starts_with(b"POSIX2_") {
        if let Some(value) = config::limit_constant(name) {
            return Ok(Value::Number(value));
        }
    }
    if let Some(selector) = config::confstr_selector(name) {
        return config::confstr(selector).map(|value| value.map_or(Value::Undefined, Value::Text));
    }
    if let Some(selector) = config::sysconf_selector(name) {
        return config::sysconf(selector).map(numeric);
    }
    if config::pathconf_selector(name).is_some() {
        return Err(EINVAL);
    }
    config::limit_constant(name).map(Value::Number).ok_or(EINVAL)
}

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands();
    let mut operand = args.next();
    if let Some(option) = operand {
        if let Some(suffix) = option.strip_prefix(b"-v") {
            let specification = if suffix.is_empty() { args.next() } else { Some(suffix) };
            match specification {
                Some(PROFILE) => operand = args.next(),
                Some(specification) => {
                    diagnostic(b"getconf", specification, b"unsupported compilation environment");
                    return 1;
                }
                None => return usage(),
            }
        }
    }
    if operand == Some(b"--") {
        operand = args.next();
    }
    let Some(name) = operand else { return usage() };
    let path = args.next();
    if args.next().is_some() {
        return usage();
    }
    let value = if let Some(path) = path {
        config::pathconf_selector(name).ok_or(EINVAL)
            .and_then(|selector| config::pathconf(path, selector)).map(numeric)
    } else {
        system_value(name)
    };
    let result = match value {
        Ok(value) => print(value),
        Err(error) => {
            let message: &[u8] = if error == EINVAL { b"invalid or inapplicable variable" } else { b"cannot read configuration" };
            diagnostic(b"getconf", name, message);
            return 1;
        }
    };
    if result.is_err() {
        diagnostic(b"getconf", b"", b"cannot write configuration");
        return 1;
    }
    0
}

fn print(value: Value) -> Result<(), u32> {
    let mut digits = [0; 20];
    let text = match value {
        Value::Text(text) => text,
        Value::Undefined => b"undefined",
        Value::Number(value) => {
            if value < 0 { write_all(1, b"-")?; }
            number(u64::from(value.unsigned_abs()), &mut digits)
        }
    };
    write_all(1, text)?;
    write_all(1, b"\n")
}

fn usage() -> i32 {
    diagnostic(b"getconf", b"", b"usage: getconf [-v specification] variable [pathname]");
    2
}
