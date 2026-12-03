#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/ar_archive.rs"]
#[allow(dead_code)]
mod ar_archive;
#[path = "common/elf32.rs"]
#[allow(dead_code)]
mod elf32;
#[path = "common/object_file.rs"]
mod object_file;
#[path = "common/lines.rs"]
#[allow(dead_code)]
mod lines;

use alloc::vec::Vec;
use dcpu32_programs::{io::diagnostic, startup::Startup};
use elf32::{Elf, Symbol};
use lines::BufferedOutput;
use object_file::load;

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

const NAME: &[u8] = b"nm";

#[derive(Clone, Copy)]
enum Radix { Decimal = 10, Octal = 8, Hex = 16 }

#[derive(Clone, Copy)]
enum Selection { All, External, Undefined }

struct Options {
    prefix: bool,
    portable: bool,
    by_value: bool,
    static_only: bool,
    full: bool,
    selection: Selection,
    radix: Radix,
}

struct Origin<'a> {
    path: &'a [u8],
    member: Option<&'a [u8]>,
}

impl Origin<'_> {
    fn write(&self, out: &mut BufferedOutput) -> Result<(), u32> {
        out.append(self.path)?;
        if let Some(member) = self.member {
            out.append(b"[")?;
            out.append(member)?;
            out.append(b"]")?;
        }
        Ok(())
    }

    fn diagnostic(&self, message: &[u8]) {
        if let Some(member) = self.member {
            let name = [self.path, b"[", member, b"]"].concat();
            diagnostic(NAME, &name, message);
        } else {
            diagnostic(NAME, self.path, message);
        }
    }
}

fn run(start: &Startup<'_>) -> i32 {
    let Some((options, paths)) = parse(start) else {
        diagnostic(NAME, b"", b"usage: nm [-APvefox] [-g|-u] [-t d|o|x] file ...");
        return 2;
    };
    let mut output = BufferedOutput::new(1);
    let mut ok = true;
    for &path in &paths {
        let root = Origin { path, member: None };
        let Ok((input, _)) = load(path) else {
            root.diagnostic(b"cannot read input");
            ok = false;
            continue;
        };
        let result = if input.starts_with(ar_archive::MAGIC) {
            if let Some(members) = ar_archive::decode(&input) {
                if members.is_empty() { root.diagnostic(b"no symbols"); }
                let mut status = Ok(true);
                for member in members {
                    let origin = Origin { path, member: Some(&member.name) };
                    match inspect(&origin, &member.data, &options, true, &mut output) {
                        Ok(valid) => ok &= valid,
                        Err(error) => {
                            status = Err(error);
                            break;
                        }
                    }
                }
                status
            } else {
                root.diagnostic(b"invalid regular ar archive");
                Ok(false)
            }
        } else {
            inspect(&root, &input, &options, paths.len() > 1, &mut output)
        };
        match result {
            Ok(valid) => ok &= valid,
            Err(_) => return output_error(),
        }
    }
    if output.flush().is_err() { return output_error(); }
    i32::from(!ok)
}

fn output_error() -> i32 {
    diagnostic(NAME, b"", b"cannot write stdout");
    1
}

fn parse<'a>(start: &Startup<'a>) -> Option<(Options, Vec<&'a [u8]>)> {
    let mut options = Options {
        prefix: false, portable: false, by_value: false, static_only: false, full: false,
        selection: Selection::All, radix: Radix::Decimal,
    };
    let mut radix = None;
    let mut args = start.operands().peekable();
    while let Some(word) = args.next_if(|word| word.len() > 1 && word[0] == b'-') {
        if word == b"--" { break; }
        let mut flags = &word[1..];
        while let Some((&flag, rest)) = flags.split_first() {
            flags = rest;
            match flag {
                b'A' => options.prefix = true,
                b'P' => options.portable = true,
                b'v' => options.by_value = true,
                b'e' => options.static_only = true,
                b'f' => options.full = true,
                b'g' if !matches!(options.selection, Selection::Undefined) => options.selection = Selection::External,
                b'u' if !matches!(options.selection, Selection::External) => options.selection = Selection::Undefined,
                b'o' => radix = Some(Radix::Octal),
                b'x' => radix = Some(Radix::Hex),
                b't' => {
                    let value = if rest.is_empty() { args.next()? } else { rest };
                    radix = Some(match value {
                        b"d" => Radix::Decimal,
                        b"o" => Radix::Octal,
                        b"x" => Radix::Hex,
                        _ => return None,
                    });
                    break;
                }
                _ => return None,
            }
        }
    }
    options.radix = radix.unwrap_or(if options.portable { Radix::Hex } else { Radix::Decimal });
    let paths = args.collect::<Vec<_>>();
    (!paths.is_empty()).then_some((options, paths))
}

fn inspect(
    origin: &Origin<'_>, input: &[u8], options: &Options, heading: bool, out: &mut BufferedOutput,
) -> Result<bool, u32> {
    let elf = match Elf::parse(input) {
        Ok(Some(elf)) => elf,
        _ => {
            // Rust rlibs may carry compiler metadata as a separate non-object member.
            if origin.member.is_some_and(|name| matches!(name, b"lib.rmeta" | b"lib.rmeta-link")) {
                origin.diagnostic(b"no symbols");
                return Ok(true);
            }
            origin.diagnostic(b"invalid or unsupported ELF32 input");
            return Ok(false);
        }
    };
    let mut symbols = Vec::new();
    let mut has_symbols = false;
    let result = elf.symbols(|mut symbol| {
        has_symbols = true;
        if matches!(symbol.kind, 3 | 4) && (!options.full || options.static_only) {
            return;
        }
        if symbol.name.is_empty() && symbol.kind == 3 && options.full {
            symbol.name = elf.redundant_name(&symbol).unwrap_or_default();
        }
        let selected = match options.selection {
            Selection::All => true,
            Selection::External => symbol.external(),
            Selection::Undefined => symbol.undefined(),
        };
        if selected && !symbol.name.is_empty() {
            symbols.push(symbol);
        }
    });
    if result.is_err() {
        origin.diagnostic(b"invalid ELF32 symbol table");
        return Ok(false);
    }
    if !has_symbols {
        origin.diagnostic(b"no symbols");
    }
    if symbols.is_empty() {
        return Ok(true);
    }
    symbols.sort_unstable_by(|a, b| {
        let names = || a.name.cmp(b.name);
        if options.by_value { a.value.cmp(&b.value).then_with(names) } else { names() }
    });
    if heading && !options.prefix {
        origin.write(out)?;
        out.append(b":\n")?;
    }
    for symbol in symbols {
        if options.prefix {
            origin.write(out)?;
            out.append(b": ")?;
        }
        write_symbol(out, options, &symbol, elf.symbol_type(&symbol))?;
    }
    Ok(true)
}

fn write_symbol(
    out: &mut BufferedOutput, options: &Options, symbol: &Symbol<'_>, kind: u8,
) -> Result<(), u32> {
    let mut value = [0; 32];
    let mut size = [0; 32];
    let value = digits(symbol.value, options.radix, &mut value);
    let size = digits(symbol.size, options.radix, &mut size);
    if options.portable {
        out.append(symbol.name)?;
        out.append(&[b' ', kind, b' '])?;
        out.append(value)?;
        out.append(b" ")?;
        out.append(size)?;
    } else {
        out.append(value)?;
        out.append(&[b' ', kind, b' '])?;
        out.append(symbol.name)?;
        out.append(b" ")?;
        out.append(size)?;
    }
    out.append(b"\n")
}

fn digits(mut value: u32, radix: Radix, output: &mut [u8; 32]) -> &[u8] {
    let radix = radix as u32;
    let mut start = output.len();
    loop {
        start -= 1;
        output[start] = b"0123456789abcdef"[(value % radix) as usize];
        value /= radix;
        if value == 0 { return &output[start..]; }
    }
}
