//! Shared command-line adapter for compress, uncompress, and zcat.
mod file;
mod gzip;
mod lzw;
mod stream;

use alloc::{format, vec::Vec};
use dcpu32_programs::{io::diagnostic, startup::Startup};
use stream::{Input, Output};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode { Compress, Decompress }

#[derive(Clone, Copy, PartialEq, Eq)]
enum Algorithm { Lzw, Gzip, Unknown }

#[allow(dead_code)] // Each binary selects one of the shared entry points.
pub(super) enum Command { Compress, Uncompress, Zcat }

impl Command {
    fn name(&self) -> &'static [u8] {
        match self { Self::Compress => b"compress", Self::Uncompress => b"uncompress", Self::Zcat => b"zcat" }
    }
}

struct Options {
    mode: Mode,
    algorithm: Algorithm,
    tuning: u8,
    stdout: bool,
    force: bool,
    verbose: bool,
}

#[derive(Clone, Copy)]
struct Counts {
    input: u64,
    output: u64,
}

enum Failure {
    NoSavings(Counts),
    Error(&'static [u8]),
}

pub(super) fn run(start: &Startup<'_>, command: Command) -> i32 {
    let name = command.name();
    let Some((options, paths)) = parse(start, command) else {
        diagnostic(name, b"", b"invalid options or operands");
        return 1;
    };
    if options.algorithm == Algorithm::Unknown {
        diagnostic(name, b"", b"unsupported compression algorithm");
        return 3;
    }
    let mut errors = false;
    let mut no_savings = false;
    for path in paths {
        match file::process(path, &options) {
            Ok(counts) => verbose(name, path, &options, counts),
            Err(Failure::NoSavings(counts)) => {
                no_savings = true;
                verbose(name, path, &options, counts);
            }
            Err(Failure::Error(message)) => {
                diagnostic(name, path, message);
                errors = true;
            }
        }
    }
    if errors { 1 } else if no_savings { 2 } else { 0 }
}

fn parse<'a>(start: &Startup<'a>, command: Command) -> Option<(Options, Vec<&'a [u8]>)> {
    let is_compress = matches!(command, Command::Compress);
    let is_zcat = matches!(command, Command::Zcat);
    let mut options = Options {
        mode: if is_compress { Mode::Compress } else { Mode::Decompress },
        algorithm: Algorithm::Lzw, tuning: 16, stdout: is_zcat, force: false, verbose: false,
    };
    let mut tuning = None;
    let mut explicit_algorithm = false;
    let mut args = start.operands().peekable();
    while let Some(word) = args.next_if(|word| word.len() > 1 && word[0] == b'-') {
        if word == b"--" { break; }
        if is_zcat { return None; }
        let mut flags = &word[1..];
        while let Some((&flag, rest)) = flags.split_first() {
            flags = rest;
            match flag {
                b'c' => options.stdout = true,
                b'd' if is_compress => options.mode = Mode::Decompress,
                b'f' => options.force = true,
                b'v' => options.verbose = true,
                b'g' if is_compress => {
                    explicit_algorithm = true;
                    options.algorithm = Algorithm::Gzip;
                }
                b'b' | b'm' if is_compress => {
                    let value = if rest.is_empty() { args.next()? } else { rest };
                    if flag == b'b' {
                        tuning = Some(core::str::from_utf8(value).ok()?.parse::<u8>().ok()?);
                    } else {
                        explicit_algorithm = true;
                        options.algorithm = match value {
                            b"lzw" => Algorithm::Lzw,
                            b"gzip" | b"deflate" => Algorithm::Gzip,
                            _ => Algorithm::Unknown,
                        };
                    }
                    break;
                }
                _ => return None,
            }
        }
    }
    if options.mode == Mode::Decompress && (tuning.is_some() || explicit_algorithm) { return None; }
    match options.algorithm {
        Algorithm::Lzw => {
            options.tuning = tuning.unwrap_or(16);
            if !(9..=16).contains(&options.tuning) { return None; }
        }
        Algorithm::Gzip => {
            options.tuning = tuning.unwrap_or(6);
            if !(1..=9).contains(&options.tuning) { return None; }
        }
        Algorithm::Unknown => {}
    }
    let mut paths: Vec<_> = args.collect();
    if options.mode == Mode::Compress && options.stdout && paths.len() > 1 { return None; }
    if paths.is_empty() { paths.push(b"-"); }
    Some((options, paths))
}

fn transform(input: i32, output: i32, options: &Options) -> Result<Counts, Failure> {
    let mut input = Input::new(input);
    let mut output = Output::new(output);
    let result = if options.mode == Mode::Compress {
        match options.algorithm {
            Algorithm::Lzw => lzw::compress(&mut input, &mut output, options.tuning),
            Algorithm::Gzip => gzip::compress(&mut input, &mut output, options.tuning),
            Algorithm::Unknown => unreachable!(),
        }
    } else {
        let header = [
            input.required().map_err(|_| Failure::Error(b"missing compression header"))?,
            input.required().map_err(|_| Failure::Error(b"missing compression header"))?,
        ];
        match header {
            lzw::MAGIC => lzw::decompress(&mut input, &mut output),
            gzip::MAGIC => gzip::decompress(&mut input, &mut output),
            _ => return Err(Failure::Error(b"unrecognized compressed format")),
        }
    };
    result.and_then(|()| output.flush()).map_err(|error| {
        if error == dcpu32_user::EINVAL && options.mode == Mode::Decompress {
            Failure::Error(b"invalid compressed data")
        } else {
            Failure::Error(b"cannot complete conversion")
        }
    })?;
    Ok(Counts { input: input.total, output: output.total })
}

fn verbose(name: &[u8], path: &[u8], options: &Options, counts: Counts) {
    if !options.verbose { return; }
    let message = if options.mode == Mode::Compress {
        let reduction = if counts.input == 0 { 0 } else {
            (i128::from(counts.input) - i128::from(counts.output)) * 1000 / i128::from(counts.input)
        };
        let sign = if reduction < 0 { "-" } else { "" };
        let value = reduction.unsigned_abs();
        format!("compression {sign}{}.{}%", value / 10, value % 10)
    } else {
        format!("expanded {} to {} bytes", counts.input, counts.output)
    };
    diagnostic(name, path, message.as_bytes());
}
