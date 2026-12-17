//! Run existing guest commands on the tablet's single console task.
#![allow(unused_attributes)] // Binary crate attributes are inert when included here.
use crate::startup::Startup;
use core::ptr;
use dcpu32_guest::StartBlock;

#[path = "bin/basename.rs"]
mod basename;
#[path = "bin/cksum.rs"]
mod cksum;
#[path = "bin/cmp.rs"]
mod cmp;
#[path = "bin/dirname.rs"]
mod dirname;
#[path = "bin/echo.rs"]
mod echo;
#[path = "bin/head.rs"]
mod head;
#[path = "bin/false.rs"]
mod no_status;
#[path = "bin/sync.rs"]
mod sync;
#[path = "bin/unlink.rs"]
mod unlink;
#[path = "bin/true.rs"]
mod yes_status;

#[path = "bin/cat.rs"]
mod cat;
#[path = "bin/df.rs"]
mod df;
#[path = "bin/link.rs"]
mod link;
#[path = "bin/mkdir.rs"]
mod mkdir;
#[path = "bin/readlink.rs"]
mod readlink;
#[path = "bin/realpath.rs"]
mod realpath;
#[path = "bin/rmdir.rs"]
mod rmdir;
#[path = "bin/tty.rs"]
mod tty;

macro_rules! commands {
    ($($module:ident = $name:literal),+ $(,)?) => {
        pub const NAMES: &[u8] = concat!($($name, " ",)+).as_bytes();
        fn dispatch(start: &Startup<'_>) -> Option<i32> {
            let name = start.name()?;
            $(if name == $name.as_bytes() { return Some($module::invoke(start)); })+
            None
        }
    }
}

commands!(
    cat = "cat",
    tty = "tty",
    link = "link",
    mkdir = "mkdir",
    rmdir = "rmdir",
    df = "df",
    realpath = "realpath",
    readlink = "readlink",
    basename = "basename",
    dirname = "dirname",
    echo = "echo",
    yes_status = "true",
    no_status = "false",
    cksum = "cksum",
    cmp = "cmp",
    head = "head",
    sync = "sync",
    unlink = "unlink",
);

pub fn run(line: &[u8]) -> Option<i32> {
    let mut storage = [0u8; 21];
    if line.len() >= storage.len() || line.contains(&0) {
        return None;
    }
    let mut argv = [ptr::null(); 11];
    let mut argc = 0;
    for (i, &byte) in line.iter().enumerate() {
        if !byte.is_ascii_whitespace() {
            if i == 0 || storage[i - 1] == 0 {
                argv[argc] = storage.as_ptr().wrapping_add(i).cast();
                argc += 1;
            }
            storage[i] = byte;
        }
    }
    let env = [ptr::null()];
    let block = StartBlock {
        version: 1,
        argc: argc as u32,
        argv: argv.as_ptr(),
        envp: env.as_ptr(),
    };
    // All strings and both vectors are NUL-terminated and live through dispatch.
    let start = unsafe { Startup::new(&block) }?;
    // Keep the console's short "cat name" form as a /tmp shortcut.
    if start.name()? == b"cat"
        && start
            .operands()
            .next()
            .is_some_and(|s| !s.starts_with(b"/") && !s.starts_with(b"-"))
    {
        return None;
    }
    if start.name()? == b"mkdir" {
        let mask = dcpu32_user::current_umask().ok()?;
        let status = dispatch(&start);
        dcpu32_user::umask(mask).ok()?;
        return status;
    }
    dispatch(&start)
}
