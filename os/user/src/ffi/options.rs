//! C ABI for process-local getopt state and diagnostics.

use core::ffi::{c_char, c_int, CStr};
use core::ptr;

use super::stdio;
use crate::options::{scan, Cursor, Outcome};

#[no_mangle]
pub static mut optarg: *mut c_char = ptr::null_mut();
#[no_mangle]
pub static mut opterr: c_int = 1;
#[no_mangle]
pub static mut optind: c_int = 1;
#[no_mangle]
pub static mut optopt: c_int = 0;

// Remember the position within a group only while optind still points at it.
static mut SCAN_POSITION: (c_int, Cursor) = (1, Cursor::Next);

/// # Safety
/// `argv` must point to `argc` readable entries. Every non-null entry and
/// `options` must point to a readable NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn getopt(argc: c_int, argv: *const *mut c_char, options: *const c_char) -> c_int {
    unsafe {
        optarg = ptr::null_mut();
        if argc <= 0 || argv.is_null() || options.is_null() {
            return -1;
        }
        let options = CStr::from_ptr(options).to_bytes();
        let options = options.strip_prefix(b"+").unwrap_or(options);
        let silent = options.starts_with(b":");
        let index = optind.max(1);
        let (previous, saved) = SCAN_POSITION;
        let cursor = if optind == previous { saved } else { Cursor::Next };
        let step = scan(options, index as usize, cursor, |i| {
            if i >= argc as usize {
                return None;
            }
            let word = argv.add(i).read();
            (!word.is_null()).then(|| CStr::from_ptr(word).to_bytes())
        });
        optind = step.index as c_int;
        SCAN_POSITION = (optind, if step.cursor == Cursor::Finished { Cursor::Next } else { step.cursor });

        match step.outcome {
            Outcome::Found(option, argument) => {
                if let Some(argument) = argument {
                    optarg = argument.as_ptr().cast_mut().cast();
                }
                option.into()
            }
            Outcome::End => -1,
            Outcome::Unknown(option) => report(argv, option, silent, false),
            Outcome::Missing(option) => {
                // POSIX counts the absent argument in getopt's optind.
                optind += 1;
                report(argv, option, silent, true)
            }
        }
    }
}

unsafe fn report(argv: *const *mut c_char, option: u8, silent: bool, missing: bool) -> c_int {
    unsafe {
        optopt = option.into();
        if !silent && opterr != 0 {
            let program = argv.read();
            let program = if program.is_null() { c"".as_ptr() } else { program.cast_const() };
            let format = if missing { c"%s: %c: option requires an argument\n" } else { c"%s: %c: illegal option\n" };
            stdio::fprintf(stdio::stderr, format.as_ptr(), program, c_int::from(option));
        }
    }
    if silent && missing { b':'.into() } else { b'?'.into() }
}
