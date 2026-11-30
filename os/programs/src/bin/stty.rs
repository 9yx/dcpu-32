#![no_std]
#![no_main]

use core::{fmt::{self, Write}, str};
use dcpu32_programs::{io::{diagnostic, write_all}, startup::Startup};
use dcpu32_user::{tcgetattr, tcgetwinsize, tcsetattr, tcsetwinsize, termios::*};

dcpu32_programs::entry!(run);

const MODES: [&[(&str, u32)]; 3] = [
    &[("icrnl", ICRNL), ("igncr", IGNCR), ("inlcr", INLCR), ("istrip", ISTRIP),
      ("ixon", IXON), ("ixany", IXANY), ("ixoff", IXOFF)],
    &[("opost", OPOST), ("onlcr", ONLCR), ("ocrnl", OCRNL), ("onocr", ONOCR), ("onlret", ONLRET)],
    &[("icanon", ICANON), ("echo", ECHO), ("echoe", ECHOE), ("echok", ECHOK),
      ("echonl", ECHONL), ("isig", ISIG), ("noflsh", NOFLSH), ("tostop", TOSTOP), ("iexten", IEXTEN)],
];
const CONTROLS: [(&str, usize); NCCS] = [
    ("eof", VEOF), ("erase", VERASE), ("kill", VKILL), ("eol", VEOL), ("min", VMIN),
    ("time", VTIME), ("intr", VINTR), ("susp", VSUSP), ("quit", VQUIT), ("start", VSTART),
    ("stop", VSTOP), ("werase", VWERASE),
];
const LEGACY_SAVE_PREFIX: &str = "dcpu32-v1:";
const SAVED_PREFIX: &str = "dcpu32-v2:";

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
            if let Some(saved) = str::from_utf8(first).ok().filter(|arg| saved_operand(arg)) {
                if args.next().is_some() {
                    return error(saved.as_bytes(), b"saved settings must be the only operand");
                }
                let Some(attrs) = restore(saved, original) else {
                    return error(saved.as_bytes(), b"invalid saved settings");
                };
                return apply_attrs(original, attrs);
            }
            return configure(original, core::iter::once(first).chain(args), &mut output);
        }
    };
    print(result, &output)
}

fn configure<'a>(original: Termios, mut args: impl Iterator<Item = &'a [u8]>, out: &mut Report) -> i32 {
    let mut attrs = original;
    let mut rows = None;
    let mut cols = None;
    let mut show_size = false;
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
            _ if saved_operand(mode) => return error(arg, b"saved settings must be the only operand"),
            _ => {
                if let Some(&(_, index)) = CONTROLS.iter().find(|&&(name, _)| name == mode) {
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
            let result = writeln!(out, "{} {}", size.ws_row, size.ws_col);
            return print(result, out);
        }
    }
    0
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

fn decimal(bytes: &[u8]) -> Option<u16> {
    if bytes.is_empty() || !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    str::from_utf8(bytes).ok()?.parse().ok()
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
    write!(out, "{SAVED_PREFIX}{:x}:{:x}:{:x}", attrs.c_iflag, attrs.c_oflag, attrs.c_lflag)?;
    for value in attrs.c_cc {
        write!(out, ":{value:02x}")?;
    }
    out.write_char('\n')
}

fn saved_operand(operand: &str) -> bool {
    operand.starts_with(SAVED_PREFIX) || operand.starts_with(LEGACY_SAVE_PREFIX)
}

fn restore(saved: &str, original: Termios) -> Option<Termios> {
    let (fields, legacy) = if let Some(fields) = saved.strip_prefix(LEGACY_SAVE_PREFIX) {
        (fields, true)
    } else {
        (saved.strip_prefix(SAVED_PREFIX)?, false)
    };
    let mut parts = fields.split(':');
    let mut fields = [0; 3];
    for (field, modes) in fields.iter_mut().zip(MODES) {
        *field = u32::from_str_radix(parts.next()?, 16).ok()?;
        let supported = modes.iter().fold(0, |mask, &(_, bit)| mask | bit);
        if *field & !supported != 0 {
            return None;
        }
    }
    let mut c_cc = original.c_cc;
    let controls = if legacy { VWERASE } else { NCCS };
    for value in &mut c_cc[..controls] {
        let part = parts.next()?;
        if part.len() != 2 || !part.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        *value = u8::from_str_radix(part, 16).ok()?;
    }
    let [c_iflag, c_oflag, mut c_lflag] = fields;
    if parts.next().is_some() {
        return None;
    }
    if legacy {
        c_lflag = (c_lflag & !IEXTEN) | (original.c_lflag & IEXTEN);
    }
    Some(Termios { c_iflag, c_oflag, c_lflag, c_cc, ..original })
}

fn report(out: &mut Report, attrs: Termios, size: WinSize, all: bool) -> fmt::Result {
    writeln!(out, "rows {} columns {}", size.ws_row, size.ws_col)?;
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
