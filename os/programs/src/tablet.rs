//! Run existing guest commands on the tablet's single console task.
#![allow(unused_attributes)] // Binary crate attributes are inert when included here.
use crate::startup::Startup;
use core::ptr;
use dcpu32_guest::StartBlock;

#[path = "bin/ar.rs"]
mod ar;
#[path = "bin/asa.rs"]
mod asa;
#[path = "bin/basename.rs"]
mod basename;
#[path = "bin/cksum.rs"]
mod cksum;
#[path = "bin/cmp.rs"]
mod cmp;
#[path = "bin/comm.rs"]
mod comm;
#[path = "bin/csplit.rs"]
mod csplit;
#[path = "bin/ctags.rs"]
mod ctags;
#[path = "bin/cut.rs"]
mod cut;
#[path = "bin/dirname.rs"]
mod dirname;
#[path = "bin/echo.rs"]
mod echo;
#[path = "bin/expand.rs"]
mod expand;
#[path = "bin/expr.rs"]
mod expr;
#[path = "bin/fold.rs"]
mod fold;
#[path = "bin/gencat.rs"]
mod gencat;
#[path = "bin/getconf.rs"]
mod getconf;
#[path = "bin/grep.rs"]
mod grep;
#[path = "bin/head.rs"]
mod head;
#[path = "bin/join.rs"]
mod join;
#[path = "bin/ln.rs"]
mod ln;
#[path = "bin/locale.rs"]
mod locale;
#[path = "bin/localedef.rs"]
mod localedef;
#[path = "bin/mesg.rs"]
mod mesg;
#[path = "bin/mkfifo.rs"]
mod mkfifo;
#[path = "bin/msgfmt.rs"]
mod msgfmt;
#[path = "bin/nl.rs"]
mod nl;
#[path = "bin/nm.rs"]
mod nm;
#[path = "bin/false.rs"]
mod no_status;
#[path = "bin/od.rs"]
mod od;
#[path = "bin/paste.rs"]
mod paste;
#[path = "bin/pathchk.rs"]
mod pathchk;
#[path = "bin/printf.rs"]
mod printf;
#[path = "bin/pwd.rs"]
mod pwd;
#[path = "bin/sed.rs"]
mod sed;
#[path = "bin/sort.rs"]
mod sort;
#[path = "bin/split.rs"]
mod split;
#[path = "bin/strings.rs"]
mod strings;
#[path = "bin/strip.rs"]
mod strip;
#[path = "bin/sync.rs"]
mod sync;
#[path = "bin/tabs.rs"]
mod tabs;
#[path = "bin/test.rs"]
mod test;
#[path = "bin/tsort.rs"]
mod tsort;
#[path = "bin/unexpand.rs"]
mod unexpand;
#[path = "bin/uniq.rs"]
mod uniq;
#[path = "bin/unlink.rs"]
mod unlink;
#[path = "bin/uudecode.rs"]
mod uudecode;
#[path = "bin/uuencode.rs"]
mod uuencode;
#[path = "bin/wc.rs"]
mod wc;
#[path = "bin/what.rs"]
mod what;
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
    localedef = "localedef",
    grep = "grep",
    nl = "nl",
    csplit = "csplit",
    sed = "sed",
    expr = "expr",
    paste = "paste",
    locale = "locale",
    od = "od",
    join = "join",
    sort = "sort",
    test = "test",
    getconf = "getconf",
    pathchk = "pathchk",
    split = "split",
    ln = "ln",
    mesg = "mesg",
    ar = "ar",
    ctags = "ctags",
    gencat = "gencat",
    msgfmt = "msgfmt",
    strip = "strip",
    asa = "asa",
    comm = "comm",
    cut = "cut",
    expand = "expand",
    fold = "fold",
    mkfifo = "mkfifo",
    nm = "nm",
    printf = "printf",
    pwd = "pwd",
    strings = "strings",
    tabs = "tabs",
    tsort = "tsort",
    unexpand = "unexpand",
    uniq = "uniq",
    uudecode = "uudecode",
    uuencode = "uuencode",
    wc = "wc",
    what = "what",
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

pub use dcpu32_user::ffi::Environment;
pub const COMMAND_BYTES: usize = 96;

pub fn run(line: &[u8], env: &Environment) -> Option<i32> {
    env.with(|envp| invoke(line, envp)).unwrap_or(Some(126))
}

fn invoke(line: &[u8], envp: *const *const core::ffi::c_char) -> Option<i32> {
    let mut storage = [0u8; COMMAND_BYTES + 1];
    if line.len() >= storage.len() || line.contains(&0) {
        return None;
    }
    let mut argv = [ptr::null(); COMMAND_BYTES.div_ceil(2) + 1];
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
    let block = StartBlock {
        version: 1,
        argc: argc as u32,
        argv: argv.as_ptr(),
        envp,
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
    if matches!(start.name()?, b"mkdir" | b"mkfifo" | b"ln") {
        let mask = dcpu32_user::current_umask().ok()?;
        let status = dispatch(&start);
        dcpu32_user::umask(mask).ok()?;
        return status;
    }
    dispatch(&start)
}
