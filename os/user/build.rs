//! Assemble the leaf routines required by the guest C ABI.
use std::{env, fmt::Write, fs, path::{Path, PathBuf}, process::Command};

fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    configuration_names(&out);
    let sources = [("src/ffi/jump.s", "jump.o"), ("src/ffi/errno.s", "errno.o"), ("src/ffi/clone.s", "clone.o")];
    for (source, _) in sources {
        println!("cargo:rerun-if-changed={source}");
    }
    println!("cargo:rerun-if-env-changed=LLVM_CONFIG");
    println!("cargo:rerun-if-env-changed=DCPU32_LLVM_PLUGIN");
    if env::var("CARGO_CFG_TARGET_ARCH").as_deref() != Ok("dcpu32") {
        return;
    }
    println!("cargo:rustc-link-arg-bin=dynamic-loader-probe=--export-dynamic-symbol=program_hook");

    let config = env::var_os("LLVM_CONFIG").unwrap_or_else(|| "llvm-config".into());
    let bin = Command::new(config).arg("--bindir").output().expect("run llvm-config");
    assert!(bin.status.success(), "llvm-config --bindir failed");
    let bin = PathBuf::from(std::str::from_utf8(&bin.stdout).unwrap().trim());
    let plugin = env::var_os("DCPU32_LLVM_PLUGIN").map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("../../target/llvm-dcpu32/libDCPU32.so"))
        .canonicalize().expect("locate the DCPU32 LLVM plugin");
    println!("cargo:rerun-if-changed={}", plugin.display());
    let archive = out.join("libdcpu32_c_abi.a");
    let mc = bin.join("llvm-mc");
    println!("cargo:rerun-if-changed={}", mc.display());
    let objects = sources.map(|(source, name)| {
        let object = out.join(name);
        assert!(Command::new(&mc).env("LD_PRELOAD", &plugin)
            .args(["-arch=dcpu32", "-triple=dcpu32-unknown-none-elf", "-filetype=obj", source, "-o"])
            .arg(&object).status().expect("run llvm-mc").success(), "assemble {source}");
        object
    });
    let ar = bin.join("llvm-ar");
    println!("cargo:rerun-if-changed={}", ar.display());
    assert!(Command::new(ar).arg("crs").arg(&archive).args(&objects)
        .status().expect("run llvm-ar").success(), "archive the C ABI routines");
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=dcpu32_c_abi");
}

fn configuration_names(out: &Path) {
    let mut output = String::new();
    for (file, prefix, table) in [
        ("include/unistd.h", "_SC_", "SYSTEM_NAMES"),
        ("include/unistd.h", "_PC_", "PATH_NAMES"),
        ("include/unistd.h", "_CS_", "STRING_NAMES"),
        ("include/limits.h", "", "LIMIT_NAMES"),
    ] {
        println!("cargo:rerun-if-changed={file}");
        writeln!(output, "const {table}: &[(&[u8], i32)] = &[").unwrap();
        let header = fs::read_to_string(file).expect("read guest configuration header");
        for line in header.lines().filter_map(|line| line.strip_prefix("#define ")) {
            let Some((key, value)) = line.split_once(' ') else { continue };
            if let (Some(name), Ok(number)) = (key.strip_prefix(prefix), value.parse::<i32>()) {
                writeln!(output, "    (b{name:?}, {number}),").unwrap();
            }
        }
        writeln!(output, "];").unwrap();
    }
    fs::write(out.join("configuration_names.rs"), output).expect("write guest configuration names");
}
