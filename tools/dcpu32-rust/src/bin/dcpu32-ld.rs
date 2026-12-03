use std::{env, process::ExitCode};

fn main() -> ExitCode {
    let args: Vec<_> = env::args().skip(1).collect();
    match args.as_slice() {
        [arg] if arg == "--version" || arg == "-v" => {
            println!("DCPU32 ELF linker {}", env!("CARGO_PKG_VERSION"));
        }
        [arg] if arg == "--help" => {
            println!("dcpu32-ld [-o FILE] [-e SYMBOL] [-E] [--export-dynamic-symbol=SYMBOL] [-shared [-soname NAME] [--needed NAME]...] [-L DIR] [-l NAME] [--gc-sections] INPUT.o|LIB.a|LIB.rlib|LIB.so ...");
        }
        _ => {
            if let Err(err) = dcpu32_rust::link_args(args) {
                eprintln!("dcpu32-ld: {err}");
                return ExitCode::FAILURE;
            }
        }
    }
    ExitCode::SUCCESS
}
