//! Guest build driver for the native LLVM target and the Cargo RV32IM bridge.
mod image;
mod lower;
mod native_link;

use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
};

const TARGET: &str = "riscv32im-unknown-none-elf";
const USAGE: &str = "dcpu32-rust build --manifest-path APP/Cargo.toml --bin NAME --output APP.elf [--target-dir DIR]\n       dcpu32-rust translate INPUT.elf OUTPUT.elf\n       dcpu32-rust link OUTPUT.elf INPUT.o...";

fn translate(input: &Path, output: &Path) -> Result<(), String> {
    let bytes = fs::read(input).map_err(|e| format!("{}: {e}", input.display()))?;
    let native = image::translate(&bytes)?;
    fs::write(output, native).map_err(|e| format!("{}: {e}", output.display()))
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
    let script = include_bytes!("../link.x");
    // Cargo fingerprints the linker argument. Changing the script must relink
    // even when all the guest Rust sources are unchanged.
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hash = DefaultHasher::new();
    script.hash(&mut hash);
    let link = target_dir.join(format!("dcpu32-{:016x}.x", hash.finish()));
    if fs::read(&link).ok().as_deref() != Some(script.as_slice()) {
        fs::write(&link, script).map_err(|e| e.to_string())?;
    }
    let cargo = env::var_os("DCPU32_GUEST_CARGO").unwrap_or_else(|| "cargo".into());
    let status = Command::new(cargo)
        .current_dir(manifest.parent().unwrap())
        .args(["rustc", "--release", "--target", TARGET, "--manifest-path"])
        .arg(&manifest)
        .arg("--target-dir")
        .arg(&target_dir)
        .args([
            "--bin",
            bin,
            "--",
            "-C",
            "relocation-model=static",
            "-C",
            "link-arg=--no-relax",
            "-C",
            "link-arg=--build-id=none",
            "-C",
        ])
        .arg(format!("link-arg=-T{}", link.display()))
        .status()
        .map_err(|e| format!("starting Cargo: {e}"))?;
    if !status.success() {
        return Err(format!("guest Cargo exited with {status}"));
    }
    translate(
        &target_dir.join(TARGET).join("release").join(bin),
        Path::new(output),
    )
}

fn main() -> ExitCode {
    let args = env::args().skip(1).collect::<Vec<_>>();
    let result = match args.as_slice() {
        [cmd, tail @ ..] if cmd == "build" => build(tail),
        [cmd, output, inputs @ ..] if cmd == "link" && !inputs.is_empty() => inputs
            .iter()
            .map(|p| fs::read(p).map_err(|e| format!("{p}: {e}")))
            .collect::<Result<Vec<_>, _>>()
            .and_then(|objects| native_link::link(&objects, "_start"))
            .and_then(|bytes| fs::write(output, bytes).map_err(|e| format!("{output}: {e}"))),
        [cmd, input, output] if cmd == "translate" => {
            translate(Path::new(input), Path::new(output))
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
