//! Tablet console adapter for PMWIN desktop settings.
#![no_std]
#![no_main]

use dcpu32_programs::{
    io::{diagnostic, number, write_all},
    startup::Startup,
};
use dcpu32_user::{
    close, ninep::pm_desktop as pm, open, read, write, EINTR, EIO, O_CLOEXEC, O_RDWR,
};
dcpu32_programs::entry!(run; allocator);

fn call(op: u32, index: i32, value: Option<i32>) -> Result<i32, u32> {
    let request = pm::request(op, index, value);
    let bytes = &request[..if value.is_some() { 16 } else { 12 }];
    let fd = open(pm::SEND_PATH, O_RDWR | O_CLOEXEC)?;
    let result = (|| {
        loop {
            match write(fd, bytes) {
                Err(EINTR) => continue,
                Ok(n) if n == bytes.len() => break,
                Err(error) => return Err(error),
                Ok(_) => return Err(EIO),
            }
        }
        let mut reply = [0; pm::SEND_RESULT_BYTES];
        loop {
            match read(fd, &mut reply) {
                Err(EINTR) => continue,
                Ok(n) if n == reply.len() => break,
                Err(error) => return Err(error),
                Ok(_) => return Err(EIO),
            }
        }
        let [error, data] = *reply.as_chunks::<4>().0 else {
            unreachable!()
        };
        if error != [0; 4] {
            return Err(EIO);
        }
        Ok(i32::from_le_bytes(data))
    })();
    let closed = close(fd);
    result.and_then(|value| closed.map(|()| value))
}

fn show(name: &[u8], index: i32) -> Result<(), u32> {
    let value = call(pm::QUERY_SYS_VALUE, index, None)?;
    write_all(1, name)?;
    write_all(1, b"=")?;
    write_all(1, number(value as u64, &mut [0; 20]))?;
    write_all(1, b"\n")
}

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands();
    let op = args.next().unwrap_or(b"list");
    let name = args.next();
    let input = args.next();
    let usage = || {
        diagnostic(
            b"pmcpl",
            b"",
            b"usage: pmcpl [list|bell|get NAME|set NAME VALUE]",
        );
        2
    };
    if args.next().is_some() {
        return usage();
    }
    let result = match (op, name, input) {
        (b"list", None, None) => pm::SETTINGS
            .iter()
            .try_for_each(|&(key, index, _, _)| show(key, index)),
        (b"bell", None, None) => match call(pm::DESKTOP_ALARM, 1, None) {
            Ok(0) => {
                diagnostic(b"pmcpl", b"bell", b"speaker unavailable");
                return 1;
            }
            other => other.map(|_| ()),
        },
        (b"get", Some(key), None) | (b"set", Some(key), Some(_)) => {
            let Some(&(_, index, min, max)) = pm::SETTINGS.iter().find(|s| s.0 == key) else {
                return usage();
            };
            if let Some(raw) = input {
                let Some(value) = core::str::from_utf8(raw)
                    .ok()
                    .and_then(|v| v.parse::<i32>().ok())
                    .filter(|v| (min..=max).contains(v))
                else {
                    diagnostic(b"pmcpl", key, b"invalid value");
                    return 2;
                };
                call(pm::SET_SYS_VALUE, index, Some(value)).and_then(|changed| {
                    if changed == 1 {
                        Ok(())
                    } else {
                        Err(EIO)
                    }
                })
            } else {
                show(key, index)
            }
        }
        _ => return usage(),
    };
    result.map_or_else(
        |error| {
            diagnostic(b"pmcpl", pm::SEND_PATH, number(error.into(), &mut [0; 20]));
            1
        },
        |_| 0,
    )
}
