//! Build a freestanding application with the native Rust target and Cargo.
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
};

const TARGET: &str = "dcpu32-unknown-none-elf";
const USAGE: &str = "dcpu32-rust build --manifest-path APP/Cargo.toml --bin NAME --output APP.elf [--target-dir DIR]\n       dcpu32-rust link OUTPUT.elf INPUT.o...";

fn run(cmd: &mut Command) -> Result<(), String> {
    let name = cmd.get_program().to_string_lossy().into_owned();
    let status = cmd.status().map_err(|e| format!("{name}: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{name} exited with {status}"))
    }
}

fn build(args: &[String]) -> Result<(), String> {
    let (mut manifest, mut bin, mut output, mut target_dir) = (None, None, None, None);
    let mut pairs = args.chunks_exact(2);
    for pair in &mut pairs {
        let slot = match pair[0].as_str() {
            "--manifest-path" => &mut manifest,
            "--bin" => &mut bin,
            "--output" => &mut output,
            "--target-dir" => &mut target_dir,
            _ => return Err(USAGE.into()),
        };
        if slot.replace(&pair[1]).is_some() {
            return Err(USAGE.into());
        }
    }
    if !pairs.remainder().is_empty() {
        return Err(USAGE.into());
    }
    let (Some(manifest), Some(bin), Some(output)) = (manifest, bin, output) else {
        return Err(USAGE.into());
    };
    if bin.is_empty() || Path::new(bin).file_name() != Some(bin.as_ref()) {
        return Err("invalid Cargo binary name".into());
    }
    let manifest = fs::canonicalize(manifest).map_err(|e| format!("{manifest}: {e}"))?;
    let target_dir = target_dir
        .map(PathBuf::from)
        .unwrap_or_else(|| manifest.parent().unwrap().join("target/dcpu32"));
    fs::create_dir_all(&target_dir).map_err(|e| e.to_string())?;
    let target_dir = fs::canonicalize(target_dir).map_err(|e| e.to_string())?;
    let cargo = env::var_os("DCPU32_GUEST_CARGO")
        .or_else(|| env::var_os("CARGO"))
        .unwrap_or_else(|| "cargo".into());
    run(Command::new(cargo)
        .current_dir(manifest.parent().unwrap())
        .args(["build", "--release", "--target", TARGET, "--manifest-path"])
        .arg(&manifest)
        .arg("--target-dir")
        .arg(&target_dir)
        .args(["--bin", bin]))?;
    let artifact = target_dir.join(TARGET).join("release").join(bin);
    let output = Path::new(output);
    if output.canonicalize().ok().as_ref() != Some(&artifact) {
        fs::copy(&artifact, output)
            .map_err(|e| format!("{} -> {}: {e}", artifact.display(), output.display()))?;
    }
    Ok(())
}

fn main() -> ExitCode {
    let args = env::args().skip(1).collect::<Vec<_>>();
    let result = match args.as_slice() {
        [cmd, tail @ ..] if cmd == "build" => build(tail),
        [cmd, output, inputs @ ..] if cmd == "link" && !inputs.is_empty() => {
            let inputs = inputs
                .iter()
                .map(|s| dcpu32_rust::Input::file(s))
                .collect::<Vec<_>>();
            dcpu32_rust::link_files(
                &inputs,
                &dcpu32_rust::LinkOptions::default(),
                Path::new(output),
            )
        }
        [cmd] if cmd == "--help" || cmd == "-h" => {
            println!("{USAGE}");
            Ok(())
        }
        _ => Err(USAGE.into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("dcpu32-rust: {e}");
            ExitCode::FAILURE
        }
    }
}
