//! Assemble the DCPU-32 reset and trap vectors beside the Rust kernel object.
use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=../arch/dcpu32/entry.s");
    println!("cargo:rerun-if-env-changed=LLVM_CONFIG");
    println!("cargo:rerun-if-env-changed=DCPU32_LLVM_PLUGIN");
    if env::var("CARGO_CFG_TARGET_ARCH").as_deref() != Ok("dcpu32") {
        return;
    }

    let config = env::var_os("LLVM_CONFIG").unwrap_or_else(|| "llvm-config".into());
    let bin = Command::new(config).arg("--bindir").output().expect("run llvm-config");
    assert!(bin.status.success(), "llvm-config --bindir failed");
    let mc = PathBuf::from(std::str::from_utf8(&bin.stdout).unwrap().trim()).join("llvm-mc");
    let plugin = env::var_os("DCPU32_LLVM_PLUGIN")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("../../target/llvm-dcpu32/libDCPU32.so"))
        .canonicalize().expect("locate the DCPU32 LLVM plugin");
    println!("cargo:rerun-if-changed={}", plugin.display());
    println!("cargo:rerun-if-changed={}", mc.display());
    let object = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("entry.o");
    let status = Command::new(mc)
        .env("LD_PRELOAD", plugin)
        .args(["-arch=dcpu32", "-triple=dcpu32-unknown-none-elf", "-filetype=obj",
               "../arch/dcpu32/entry.s", "-o"])
        .arg(&object).status().expect("run llvm-mc");
    assert!(status.success(), "assembling the kernel entry failed");
    println!("cargo:rustc-link-arg-bin=microkernel={}", object.display());
}
