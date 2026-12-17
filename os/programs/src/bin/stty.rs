#![no_std]
#![no_main]

use core::{fmt::{self, Write}, str};
use dcpu32_programs::{io::{diagnostic, write_all}, startup::Startup};
use dcpu32_user::{tcgetattr, tcgetwinsize, tcsetattr, tcsetwinsize, termios::*};

dcpu32_programs::entry!(run; allocator);

const MODES: [&[(&str, u32)]; 3] = [
    &[("icrnl", ICRNL), ("igncr", IGNCR), ("inlcr", INLCR), ("istrip", ISTRIP), ("inpck", INPCK),
      ("ixon", IXON), ("ixany", IXANY), ("ixoff", IXOFF)],
    &[("opost", OPOST), ("onlcr", ONLCR), ("ocrnl", OCRNL), ("onocr", ONOCR), ("onlret", ONLRET)],
    &[("icanon", ICANON), ("echo", ECHO), ("echoe", ECHOE), ("echok", ECHOK),
      ("echonl", ECHONL), ("echoctl", ECHOCTL), ("isig", ISIG), ("noflsh", NOFLSH), ("tostop", TOSTOP),
      ("iexten", IEXTEN)],
];
const CONTROLS: [(&str, usize); NCCS] = [
    ("eof", VEOF), ("erase", VERASE), ("kill", VKILL), ("eol", VEOL), ("min", VMIN),
    ("time", VTIME), ("intr", VINTR), ("susp", VSUSP), ("quit", VQUIT), ("start", VSTART),
    ("stop", VSTOP), ("werase", VWERASE), ("lnext", VLNEXT),
];
const SAVED_PREFIX: &str = "dcpu32-v5:";
const SAVED_FORMATS: [(&str, usize, u32); 5] = [
    ("dcpu32-v1:", VWERASE, IEXTEN | ECHOCTL),
    ("dcpu32-v2:", VLNEXT, ECHOCTL),
    ("dcpu32-v3:", NCCS, ECHOCTL),
    ("dcpu32-v4:", NCCS, 0),
    (SAVED_PREFIX, NCCS, 0),
];

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands();
    let mut first = args.next();
    let allow_options = first != Some(b"--");
    if !allow_options {
        first = args.next();
    }
    if allow_options && matches!(first, Some(b"-a" | b"-g")) && args.next().is_some() {
        return error(b"", b"usage: stty [-a|-g] or stty mode ...");
    }
    #[cfg(target_arch = "aarch64")]
    if first.is_some() && !(allow_options && matches!(first, Some(b"-a" | b"-g"))) {
        return error(b"", b"shared console settings are read-only");
    }
    let Ok(original) = tcgetattr(0) else {
        return error(b"", b"cannot read terminal settings from standard input");
    };
    let mut output = Report { bytes: [0; 512], len: 0 };
    let result = match (allow_options, first) {
        (true, Some(b"-g")) => save(&mut output, original),
        (true, Some(b"-a")) | (_, None) => {
            let Ok(size) = tcgetwinsize(0) else {
                return error(b"", b"cannot read terminal size");
            };
            report(&mut output, original, size, first.is_some())
        }
        (_, Some(first)) => {
            if let Some((saved, controls, preserved, speeds)) = str::from_utf8(first).ok().and_then(saved_fields) {
                if args.next().is_some() {
                    return error(first, b"saved settings must be the only operand");
                }
                let Some(attrs) = restore(saved, controls, preserved, speeds, original) else {
                    return error(first, b"invalid saved settings");
                };
                return apply_attrs(original, attrs);
            }
            return configure(original, core::iter::once(first).chain(args), &mut output);
        }
    };
    print(result, &output)
}

fn configure<'a>(original: Termios, args: impl Iterator<Item = &'a [u8]>, out: &mut Report) -> i32 {
    let mut args = args.peekable();
    let mut attrs = original;
    let mut rows = None;
    let mut cols = None;
    let mut show_size = false;
    let mut show_speed = false;
    while let Some(arg) = args.next() {
        let Ok(mode) = str::from_utf8(arg) else {
            return error(arg, b"invalid terminal mode");
        };
        match mode {
            "sane" => attrs = Termios::INITIAL,
            "ek" => {
                attrs.c_cc[VERASE] = Termios::INITIAL.c_cc[VERASE];
                attrs.c_cc[VKILL] = Termios::INITIAL.c_cc[VKILL];
            }
            "nl" => attrs.c_iflag &= !ICRNL,
            "-nl" => attrs.c_iflag = (attrs.c_iflag & !(INLCR | IGNCR)) | ICRNL,
            "size" => show_size = true,
            "speed" if !args.peek().is_some_and(|next| number(next).is_some()) => show_speed = true,
            "speed" | "ispeed" | "ospeed" => {
                let Some(speed) = args.next().and_then(number).and_then(speed_for_baud) else {
                    return error(arg, b"expected a supported baud rate");
                };
                let set = match mode {
                    "ispeed" => cfsetispeed,
                    "ospeed" => cfsetospeed,
                    _ => cfsetspeed,
                };
                if set(&mut attrs, speed).is_err() {
                    return error(arg, b"invalid baud rate");
                }
            }
            "rows" | "cols" => {
                let Some(value) = args.next().and_then(decimal) else {
                    return error(arg, b"expected a window dimension from 0 to 65535");
                };
                if mode == "rows" {
                    rows = Some(value);
                } else {
                    cols = Some(value);
                }
            }
            _ if saved_fields(mode).is_some() => return error(arg, b"saved settings must be the only operand"),
            _ => {
                if let Some(baud) = number(arg) {
                    if speed_for_baud(baud).is_none_or(|speed| cfsetspeed(&mut attrs, speed).is_err()) {
                        return error(arg, b"unsupported baud rate");
                    }
                } else if let Some(&(_, index)) = CONTROLS.iter().find(|&&(name, _)| name == mode) {
                    let numeric = matches!(index, VMIN | VTIME);
                    let Some(value) = args.next().and_then(|value| control_value(value, numeric)) else {
                        return error(arg, b"invalid control character or read parameter");
                    };
                    attrs.c_cc[index] = value;
                } else if !set_mode(&mut attrs, mode) {
                    return error(arg, b"unsupported terminal mode");
                }
            }
        }
    }

    let mut window = None;
    if rows.is_some() || cols.is_some() || show_size {
        let Ok(previous) = tcgetwinsize(0) else {
            return error(b"", b"cannot read terminal size");
        };
        let size = WinSize {
            ws_row: rows.unwrap_or(previous.ws_row),
            ws_col: cols.unwrap_or(previous.ws_col),
        };
        window = Some((previous, size));
    }
    let status = apply_attrs(original, attrs);
    if status != 0 {
        return status;
    }
    if let Some((previous, size)) = window {
        if size != previous && tcsetwinsize(0, &size).is_err() {
            return error(b"", b"cannot set terminal size");
        }
        if show_size {
            if writeln!(out, "{} {}", size.ws_row, size.ws_col).is_err() {
                return print(Err(fmt::Error), out);
            }
        }
    }
    if show_speed {
        let output = baud_rate(cfgetospeed(&attrs)).unwrap();
        if writeln!(out, "{output}").is_err() {
            return print(Err(fmt::Error), out);
        }
    }
    if show_size || show_speed { print(Ok(()), out) } else { 0 }
}

fn apply_attrs(original: Termios, attrs: Termios) -> i32 {
    if attrs != original && tcsetattr(0, TCSADRAIN, &attrs).is_err() {
        return error(b"", b"cannot set terminal attributes");
    }
    0
}

fn set_mode(attrs: &mut Termios, mode: &str) -> bool {
    let (name, enabled) = mode.strip_prefix('-').map_or((mode, true), |name| (name, false));
    let fields = [&mut attrs.c_iflag, &mut attrs.c_oflag, &mut attrs.c_lflag];
    for (field, modes) in fields.into_iter().zip(MODES) {
        if let Some(&(_, bit)) = modes.iter().find(|&&(candidate, _)| candidate == name) {
            if enabled {
                *field |= bit;
            } else {
                *field &= !bit;
            }
            return true;
        }
    }
    false
}

fn number(bytes: &[u8]) -> Option<u32> {
    if bytes.is_empty() || !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    str::from_utf8(bytes).ok()?.parse().ok()
}

fn decimal(bytes: &[u8]) -> Option<u16> {
    u16::try_from(number(bytes)?).ok()
}

fn control_value(bytes: &[u8], numeric: bool) -> Option<u8> {
    if numeric {
        return u8::try_from(decimal(bytes)?).ok();
    }
    match bytes {
        b"undef" | b"^-" => Some(0),
        b"^?" => Some(127),
        [b'^', byte] if (b'@'..=b'_').contains(&byte.to_ascii_uppercase()) => Some(byte & 0x1f),
        [byte] => Some(*byte),
        _ => None,
    }
}

fn save(out: &mut Report, attrs: Termios) -> fmt::Result {
    write!(out, "{SAVED_PREFIX}{:x}:{:x}:{:x}:{:x}:{:x}",
           attrs.c_iflag, attrs.c_oflag, attrs.c_lflag, cfgetispeed(&attrs), cfgetospeed(&attrs))?;
    for value in attrs.c_cc {
        write!(out, ":{value:02x}")?;
    }
    out.write_char('\n')
}

fn saved_fields(operand: &str) -> Option<(&str, usize, u32, bool)> {
    SAVED_FORMATS.into_iter().find_map(|(prefix, count, preserved)| {
        operand.strip_prefix(prefix).map(|fields| (fields, count, preserved, prefix == SAVED_PREFIX))
    })
}

fn restore(saved: &str, controls: usize, preserved: u32, speeds: bool, original: Termios) -> Option<Termios> {
    let mut parts = saved.split(':');
    let mut fields = [0; 3];
    for (field, modes) in fields.iter_mut().zip(MODES) {
        *field = u32::from_str_radix(parts.next()?, 16).ok()?;
        let supported = modes.iter().fold(0, |mask, &(_, bit)| mask | bit);
        if *field & !supported != 0 {
            return None;
        }
    }
    let mut attrs = original;
    if speeds {
        let input = Speed::from_str_radix(parts.next()?, 16).ok()?;
        let output = Speed::from_str_radix(parts.next()?, 16).ok()?;
        cfsetispeed(&mut attrs, input).ok()?;
        cfsetospeed(&mut attrs, output).ok()?;
    }
    let mut c_cc = original.c_cc;
    for value in &mut c_cc[..controls] {
        let part = parts.next()?;
        if part.len() != 2 || !part.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        *value = u8::from_str_radix(part, 16).ok()?;
    }
    let [c_iflag, c_oflag, c_lflag] = fields;
    if parts.next().is_some() {
        return None;
    }
    let c_lflag = (c_lflag & !preserved) | (original.c_lflag & preserved);
    Some(Termios { c_iflag, c_oflag, c_lflag, c_cc, ..attrs })
}

fn report(out: &mut Report, attrs: Termios, size: WinSize, all: bool) -> fmt::Result {
    writeln!(out, "rows {} columns {}", size.ws_row, size.ws_col)?;
    let input = baud_rate(cfgetispeed(&attrs)).ok_or(fmt::Error)?;
    let output = baud_rate(cfgetospeed(&attrs)).ok_or(fmt::Error)?;
    if input == output {
        writeln!(out, "speed {output} baud")?;
    } else {
        writeln!(out, "ispeed {input} baud, ospeed {output} baud")?;
    }
    for (name, index) in CONTROLS {
        let value = attrs.c_cc[index];
        if !all && value == Termios::INITIAL.c_cc[index] {
            continue;
        }
        write!(out, "{name} = ")?;
        if matches!(index, VMIN | VTIME) {
            write!(out, "{value}")?;
        } else {
            match value {
                0 => out.write_str("<undef>")?,
                1..=31 => write!(out, "^{}", char::from(value + b'@'))?,
                127 => out.write_str("^?")?,
                b'!'..=b'~' => out.write_char(char::from(value))?,
                _ => write!(out, "0x{value:02x}")?,
            }
        }
        out.write_str(";\n")?;
    }
    let fields = [attrs.c_iflag, attrs.c_oflag, attrs.c_lflag];
    let defaults = [Termios::INITIAL.c_iflag, Termios::INITIAL.c_oflag, Termios::INITIAL.c_lflag];
    for ((field, initial), modes) in fields.into_iter().zip(defaults).zip(MODES) {
        for &(name, bit) in modes {
            if all || (field ^ initial) & bit != 0 {
                let prefix = if field & bit == 0 { "-" } else { "" };
                writeln!(out, "{prefix}{name}")?;
            }
        }
    }
    Ok(())
}

struct Report {
    bytes: [u8; 512],
    len: usize,
}

impl Write for Report {
    fn write_str(&mut self, value: &str) -> fmt::Result {
        let end = self.len + value.len();
        self.bytes.get_mut(self.len..end).ok_or(fmt::Error)?.copy_from_slice(value.as_bytes());
        self.len = end;
        Ok(())
    }
}

fn print(result: fmt::Result, output: &Report) -> i32 {
    if result.is_err() || write_all(1, &output.bytes[..output.len]).is_err() {
        return error(b"", b"cannot write terminal settings");
    }
    0
}

fn error(operand: &[u8], message: &[u8]) -> i32 {
    diagnostic(b"stty", operand, message);
    1
}
