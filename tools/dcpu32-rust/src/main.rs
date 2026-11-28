//! Build Rust applications from whole-program LLVM bitcode and link native DCPU32 objects.
mod native_link;

use std::{
    env, fs, io,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
};

const TARGET: &str = "riscv32im-unknown-none-elf";
const USAGE: &str = "dcpu32-rust build --manifest-path APP/Cargo.toml --bin NAME --output APP.elf [--target-dir DIR]\n       dcpu32-rust link OUTPUT.elf INPUT.o...";

fn llvm_config(option: &str) -> Result<String, String> {
    let tool = env::var_os("LLVM_CONFIG").unwrap_or_else(|| "llvm-config".into());
    let output = Command::new(tool)
        .arg(option)
        .output()
        .map_err(|e| format!("llvm-config: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "llvm-config {option}: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    String::from_utf8(output.stdout)
        .map(|s| s.trim().to_owned())
        .map_err(|e| e.to_string())
}

fn run(cmd: &mut Command) -> Result<(), String> {
    let name = cmd.get_program().to_string_lossy().into_owned();
    let status = cmd.status().map_err(|e| format!("{name}: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{name} exited with {status}"))
    }
}

struct BuildDir(PathBuf);
impl BuildDir {
    fn new(parent: &Path) -> Result<Self, String> {
        for id in 0u32.. {
            let path = parent.join(format!("dcpu32-{}-{id}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(format!("{}: {e}", path.display())),
            }
        }
        Err("no free build directory".into())
    }
}
impl Drop for BuildDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn link(inputs: &[impl AsRef<Path>], output: &Path) -> Result<(), String> {
    let objects = inputs
        .iter()
        .map(|p| {
            let p = p.as_ref();
            fs::read(p).map_err(|e| format!("{}: {e}", p.display()))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let bytes = native_link::link(&objects, "_start")?;
    fs::write(output, bytes).map_err(|e| format!("{}: {e}", output.display()))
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
    let version = llvm_config("--version")?;
    if version != "23.1.6" {
        return Err(format!("LLVM 23.1.6 required, found {version}"));
    }
    let llvm = PathBuf::from(llvm_config("--bindir")?);
    let plugin = env::var_os("DCPU32_PLUGIN")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/llvm-dcpu32/libDCPU32.so")
        });
    let plugin = fs::canonicalize(&plugin).map_err(|e| format!("{}: {e}", plugin.display()))?;
    let cargo = env::var_os("DCPU32_GUEST_CARGO").unwrap_or_else(|| "cargo".into());

    // Fat LTO includes Rust dependencies and core. LLD's emit-llvm mode
    // returns the linked bitcode as Cargo's executable artifact.
    run(Command::new(cargo)
        .current_dir(manifest.parent().unwrap())
        .env("CARGO_PROFILE_RELEASE_LTO", "fat")
        .env("CARGO_PROFILE_RELEASE_PANIC", "abort")
        .args(["rustc", "--release", "--target", TARGET, "--manifest-path"])
        .arg(&manifest)
        .arg("--target-dir")
        .arg(&target_dir)
        .args([
            "--bin",
            bin,
            "--",
            "-Clinker-plugin-lto",
            "-Crelocation-model=static",
            "-Clink-arg=--plugin-opt=emit-llvm",
        ]))?;

    let work = BuildDir::new(&target_dir)?;
    let app = work.0.join("app.o");
    let runtime = work.0.join("runtime.o");
    let asm = work.0.join("runtime.s");
    fs::write(&asm, include_bytes!("../../llvm-dcpu32/runtime.s")).map_err(|e| e.to_string())?;
    run(Command::new(llvm.join("llc"))
        .arg("-load")
        .arg(&plugin)
        .args([
            "-march=dcpu32",
            "-mtriple=dcpu32-unknown-none-elf",
            "-mcpu=generic",
            "-O2",
            "-verify-machineinstrs",
            "-filetype=obj",
        ])
        .arg(target_dir.join(TARGET).join("release").join(bin))
        .arg("-o")
        .arg(&app))?;
    let mut preload = plugin.into_os_string();
    if let Some(existing) = env::var_os("LD_PRELOAD").filter(|s| !s.is_empty()) {
        preload.push(":");
        preload.push(existing);
    }
    run(Command::new(llvm.join("llvm-mc"))
        .env("LD_PRELOAD", preload)
        .args([
            "-arch=dcpu32",
            "-triple=dcpu32-unknown-none-elf",
            "-filetype=obj",
        ])
        .arg(&asm)
        .arg("-o")
        .arg(&runtime))?;
    link(&[app, runtime], Path::new(output))
}

fn main() -> ExitCode {
    let args = env::args().skip(1).collect::<Vec<_>>();
    let result = match args.as_slice() {
        [cmd, tail @ ..] if cmd == "build" => build(tail),
        [cmd, output, inputs @ ..] if cmd == "link" && !inputs.is_empty() => {
            link(inputs, Path::new(output))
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
