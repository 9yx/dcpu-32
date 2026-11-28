#![no_std]
#![no_main]

use dcpu32_programs::{
    count::{Counter, Counts, Fields},
    io::{diagnostic, input, number, write_all},
    startup::Startup,
};
use dcpu32_user::read;

const NAME: &[u8] = b"wc";
const BUFFER: usize = 4096;

dcpu32_programs::entry!(run);

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut bits = 0;
    while let Some(option) = args.peek().copied().filter(|arg| arg.len() > 1 && arg[0] == b'-') {
        args.next();
        if option == b"--" {
            break;
        }
        for &flag in &option[1..] {
            bits |= match flag {
                b'l' => Fields::LINES,
                b'w' => Fields::WORDS,
                b'c' => Fields::BYTES,
                b'm' => Fields::CHARS,
                _ => {
                    diagnostic(NAME, option, b"unknown option");
                    return 1;
                }
            };
        }
    }
    let show = Fields::new(bits);
    if show.has(Fields::BYTES) && show.has(Fields::CHARS) {
        diagnostic(NAME, b"", b"-c and -m are mutually exclusive");
        return 1;
    }
    let Some(first) = args.next() else {
        return i32::from(run_input(b"-", None, show).is_err());
    };
    let multiple = args.peek().is_some();
    let mut total = Counts::default();
    let mut error = false;
    for file in core::iter::once(first).chain(args) {
        match run_input(file, Some(file), show) {
            Ok(counts) => total.add(counts),
            Err(()) => error = true,
        }
    }
    if multiple && report(total, Some(b"total"), show).is_err() {
        diagnostic(NAME, b"", b"cannot write stdout");
        error = true;
    }
    i32::from(error)
}

fn run_input(file: &[u8], label: Option<&[u8]>, show: Fields) -> Result<Counts, ()> {
    let result = input(file, |fd| {
        let mut counter = Counter::default();
        let mut data = [0; BUFFER];
        loop {
            let n = read(fd, &mut data)?;
            if n == 0 {
                return Ok(counter.counts());
            }
            counter.push(&data[..n], show);
        }
    });
    let counts = result.map_err(|_| diagnostic(NAME, file, b"cannot read input"))?;
    report(counts, label, show).map_err(|_| diagnostic(NAME, b"", b"cannot write stdout"))?;
    Ok(counts)
}

fn report(counts: Counts, label: Option<&[u8]>, show: Fields) -> Result<(), u32> {
    let mut digits = [0; 20];
    let mut out = [0; 63];
    let mut used = 0;
    for (field, value) in [
        (Fields::LINES, counts.lines),
        (Fields::WORDS, counts.words),
        (Fields::BYTES | Fields::CHARS, counts.bytes),
    ] {
        if show.has(field) {
            if used != 0 {
                out[used] = b' ';
                used += 1;
            }
            let decimal = number(value, &mut digits);
            out[used..used + decimal.len()].copy_from_slice(decimal);
            used += decimal.len();
        }
    }
    if let Some(label) = label {
        out[used] = b' ';
        write_all(1, &out[..=used])?;
        write_all(1, label)?;
        write_all(1, b"\n")
    } else {
        out[used] = b'\n';
        write_all(1, &out[..=used])
    }
}
