//! Assemble the leaf routines required by the guest C ABI.
use std::{env, path::PathBuf, process::Command};

fn main() {
    let source = "src/ffi/jump.s";
    println!("cargo:rerun-if-changed={source}");
    println!("cargo:rerun-if-env-changed=LLVM_CONFIG");
    println!("cargo:rerun-if-env-changed=DCPU32_LLVM_PLUGIN");
    if env::var("CARGO_CFG_TARGET_ARCH").as_deref() != Ok("dcpu32") {
        return;
    }

    let config = env::var_os("LLVM_CONFIG").unwrap_or_else(|| "llvm-config".into());
    let bin = Command::new(config).arg("--bindir").output().expect("run llvm-config");
    assert!(bin.status.success(), "llvm-config --bindir failed");
    let bin = PathBuf::from(std::str::from_utf8(&bin.stdout).unwrap().trim());
    let plugin = env::var_os("DCPU32_LLVM_PLUGIN").map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("../../target/llvm-dcpu32/libDCPU32.so"))
        .canonicalize().expect("locate the DCPU32 LLVM plugin");
    println!("cargo:rerun-if-changed={}", plugin.display());
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let object = out.join("jump.o");
    let archive = out.join("libdcpu32_c_jump.a");
    let mc = bin.join("llvm-mc");
    println!("cargo:rerun-if-changed={}", mc.display());
    assert!(Command::new(mc).env("LD_PRELOAD", &plugin)
        .args(["-arch=dcpu32", "-triple=dcpu32-unknown-none-elf", "-filetype=obj", source, "-o"])
        .arg(&object).status().expect("run llvm-mc").success(), "assemble the jump routines");
    let ar = bin.join("llvm-ar");
    println!("cargo:rerun-if-changed={}", ar.display());
    assert!(Command::new(ar).arg("crs").arg(&archive).arg(&object)
        .status().expect("run llvm-ar").success(), "archive the jump routines");
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=dcpu32_c_jump");
}
