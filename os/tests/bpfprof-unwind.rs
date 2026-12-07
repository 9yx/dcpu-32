//! Run with rustc --edition 2021 --test os/tests/bpfprof-unwind.rs.
#![allow(dead_code)]
extern crate alloc;

#[path = "../programs/src/bin/common/elf32.rs"]
mod elf32;
#[path = "../programs/src/bin/bpfprof/unwind.rs"]
mod unwind;
