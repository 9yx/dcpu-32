use crate::{link_files, Input, LinkOptions};
use std::{env, fs, path::PathBuf};

// Rust's Unix response files use GNU quoting (backslash also quotes a newline).
fn response_words(text: &str) -> Result<Vec<String>, String> {
    let mut args = Vec::new();
    let mut word = String::new();
    let mut quoted = None;
    let mut escaped = false;
    let mut started = false;
    for c in text.chars() {
        if escaped {
            word.push(c);
            escaped = false;
        } else if c == '\\' {
            escaped = true;
            started = true;
        } else if quoted == Some(c) {
            quoted = None;
        } else if quoted.is_none() && (c == '\'' || c == '"') {
            quoted = Some(c);
            started = true;
        } else if quoted.is_none() && c.is_whitespace() {
            if started {
                args.push(std::mem::take(&mut word));
                started = false;
            }
        } else {
            word.push(c);
            started = true;
        }
    }
    if escaped || quoted.is_some() {
        return Err("unterminated quote or escape in response file".into());
    }
    if started {
        args.push(word);
    }
    Ok(args)
}

fn expand(args: Vec<String>, depth: usize, out: &mut Vec<String>) -> Result<(), String> {
    for arg in args {
        if let Some(path) = arg.strip_prefix('@') {
            if depth >= 16 {
                return Err("nested linker response files exceed depth 16".into());
            }
            let text = fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
            expand(response_words(&text)?, depth + 1, out)?;
        } else {
            out.push(arg);
        }
    }
    Ok(())
}

pub fn link_args(args: Vec<String>) -> Result<(), String> {
    enum Argument {
        File(String),
        Library { name: String, static_only: bool },
        Needed(String),
    }

    let mut expanded = Vec::new();
    expand(args, 0, &mut expanded)?;
    let mut args = expanded.into_iter();
    let mut output = PathBuf::from("a.out");
    let mut opts = LinkOptions::default();
    let mut dirs = Vec::<PathBuf>::new();
    let mut inputs_in_order = Vec::new();
    let mut whole = false;
    let mut static_only = false;
    let mut saved_states = Vec::new();
    let mut groups = 0u32;
    while let Some(arg) = args.next() {
        let mut value = || {
            args.next()
                .ok_or_else(|| format!("missing value after {arg}"))
        };
        match arg.as_str() {
            "-o" | "--output" => output = value()?.into(),
            "-e" | "--entry" => opts.entry = value()?,
            "-u" | "--undefined" => opts.undefined.push(value()?),
            "-L" | "--library-path" => dirs.push(value()?.into()),
            "-l" | "--library" => inputs_in_order.push((Argument::Library { name: value()?, static_only }, whole)),
            "-shared" | "--shared" => opts.shared = true,
            "-soname" | "--soname" => opts.soname = Some(value()?),
            "--needed" => inputs_in_order.push((Argument::Needed(value()?), whole)),
            "-E" | "--export-dynamic" => opts.export_dynamic = true,
            "--no-export-dynamic" => opts.export_dynamic = false,
            "--export-dynamic-symbol" => opts.export_symbols.push(value()?),
            "--gc-sections" => opts.gc_sections = true,
            "--no-gc-sections" => opts.gc_sections = false,
            "--push-state" => saved_states.push((whole, static_only)),
            "--pop-state" => (whole, static_only) = saved_states.pop().ok_or("unmatched --pop-state")?,
            "--whole-archive" => whole = true,
            "--no-whole-archive" => whole = false,
            "--start-group" | "-(" => groups += 1,
            "--end-group" | "-)" => {
                groups = groups.checked_sub(1).ok_or("unmatched --end-group")?
            }
            "-flavor" if value()? == "gnu" => {}
            "-z" => match value()?.as_str() {
                "text" => opts.forbid_text_relocations = true,
                "noexecstack" | "norelro" | "now" => {}
                other => return Err(format!("unsupported -z {other}")),
            },
            "-Bstatic" | "-static" | "--static" => static_only = true,
            "-Bdynamic" => static_only = false,
            "-Bsymbolic" => opts.symbolic = true,
            "-Bno-symbolic" => opts.symbolic = false,
            // The profile records all direct dynamic inputs in encounter order.
            "--as-needed"
            | "--no-as-needed"
            | "--no-undefined"
            | "--no-dynamic-linker"
            | "-O0"
            | "-O1"
            | "-O2"
            | "-O3"
            | "--build-id=none"
            | "--fatal-warnings" => {}
            "--strip-debug" | "-S" => opts.strip_debug = true,
            "--strip-all" | "-s" => opts.strip = true,
            "--profile-symbols" => opts.profile_symbols = true,
            _ if arg.starts_with("--entry=") => opts.entry = arg[8..].into(),
            _ if arg.starts_with("--output=") => output = arg[9..].into(),
            _ if arg.starts_with("--undefined=") => opts.undefined.push(arg[12..].to_owned()),
            _ if arg.starts_with("--export-dynamic-symbol=") => {
                opts.export_symbols.push(arg["--export-dynamic-symbol=".len()..].to_owned());
            }
            _ if arg.starts_with("--library-path=") => dirs.push(arg[15..].into()),
            _ if arg.starts_with("--library=") => inputs_in_order.push((
                Argument::Library { name: arg[10..].to_owned(), static_only }, whole,
            )),
            _ if arg.starts_with("-u") => opts.undefined.push(arg[2..].to_owned()),
            _ if arg.starts_with("-L") => dirs.push(arg[2..].into()),
            _ if arg.starts_with("-l") => inputs_in_order.push((
                Argument::Library { name: arg[2..].to_owned(), static_only }, whole,
            )),
            _ if arg.starts_with('-') => return Err(format!("unsupported linker argument {arg}")),
            _ => inputs_in_order.push((Argument::File(arg), whole)),
        }
    }
    if groups != 0 {
        return Err("unclosed --start-group".into());
    }
    if opts.soname.is_some() && !opts.shared {
        return Err("soname requires -shared".into());
    }
    let mut inputs = Vec::new();
    for (arg, whole_archive) in inputs_in_order {
        let path = match arg {
            Argument::File(name) => name.into(),
            Argument::Needed(name) => {
                inputs.push(Input::Needed(name));
                continue;
            }
            Argument::Library { name, static_only } => {
                let names = match name.strip_prefix(':') {
                    Some(exact) => vec![exact.to_owned()],
                    None if opts.shared && !static_only => {
                        vec![format!("lib{name}.so"), format!("lib{name}.a")]
                    }
                    None => vec![format!("lib{name}.a")],
                };
                dirs.iter()
                    .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
                    .find(|path| path.is_file())
                    .ok_or_else(|| format!("library {name} not found in -L paths"))?
            }
        };
        inputs.push(Input::File { path, whole_archive });
    }
    opts.runtime = if let Some(path) = env::var_os("DCPU32_RUNTIME") {
        Some(path.into())
    } else {
        let path = env::current_exe()
            .map_err(|e| e.to_string())?
            .with_file_name("dcpu32-runtime.o");
        path.is_file().then_some(path)
    };
    link_files(&inputs, &opts, &output)
}
