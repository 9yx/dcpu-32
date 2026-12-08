//! Compile a single PO input for the guest root filesystem.
extern crate alloc;

#[path = "../common/c_escape.rs"]
mod c_escape;
#[path = "../common/po_string.rs"]
mod po_string;
mod format;
mod mo;
mod po;

use std::{env, fs, io::{self, Write}, process::ExitCode};

fn compile() -> Result<(), String> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [source] = args.as_slice() else {
        return Err("usage: msgfmt-host source.po".into());
    };
    let input = fs::read(source).map_err(|error| error.to_string())?;
    let mut catalogs = po::Catalogs::new();
    po::compile(&input, &mut catalogs, true, false, true).map_err(|error| {
        format!("{}:{}: {}", source.to_string_lossy(), error.line, String::from_utf8_lossy(error.message))
    })?;
    let (domain, catalog) = catalogs.into_iter().next().ok_or("missing catalog")?;
    debug_assert_eq!(domain, b"messages");
    let data = mo::encode(&catalog.entries).ok_or("cannot encode MO output")?;
    io::stdout().lock().write_all(&data).map_err(|error| error.to_string())
}

fn main() -> ExitCode {
    match compile() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
