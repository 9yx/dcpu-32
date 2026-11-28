//! C startup environment and the exec family.

use super::{bounded_string, failure, EFAULT};
use crate::{
    client::{exec_encoded, fexec_encoded},
    exec::{execvp_with_args, Arguments, MAX_STRINGS},
    E2BIG, ENAMETOOLONG, PATH_MAX,
};
use core::{convert::Infallible, ffi::{c_char, c_int, CStr, VaList}};

/// A C program's entry point initializes this from the startup block.
#[allow(non_upper_case_globals)]
#[no_mangle]
pub static mut environ: *mut *mut c_char = core::ptr::null_mut();

unsafe fn inherited_environment() -> *const *const c_char {
    const EMPTY_ENV: &[*const c_char] = &[core::ptr::null()];
    let current = unsafe { environ };
    if current.is_null() { EMPTY_ENV.as_ptr() } else { current.cast() }
}

pub(crate) unsafe fn caller_path<'a>() -> Option<&'a [u8]> {
    let mut entries = unsafe { inherited_environment() };
    loop {
        let entry = unsafe { entries.read() };
        if entry.is_null() {
            return None;
        }
        if let Some(path) = unsafe { CStr::from_ptr(entry) }.to_bytes().strip_prefix(b"PATH=") {
            return Some(path);
        }
        entries = unsafe { entries.add(1) };
    }
}

fn status(result: Result<Infallible, u32>) -> c_int {
    match result {
        Err(errno) => failure(errno as c_int) as c_int,
        Ok(never) => match never {},
    }
}

/// # Safety
/// The path and each vector element are readable NUL-terminated C strings.
/// Both vectors are readable arrays ending in a null pointer. All inputs
/// must remain valid for this call. Success replaces the calling program.
#[no_mangle]
pub unsafe extern "C" fn execve(
    path: *const core::ffi::c_char,
    argv: *const *const core::ffi::c_char,
    envp: *const *const core::ffi::c_char,
) -> c_int {
    match unsafe { bounded_string(path, crate::PATH_MAX, crate::ENAMETOOLONG) } {
        Ok(path) => status(unsafe { encode_c_arguments(argv, envp) }.and_then(|mut args| exec_encoded(path, args.encoded()))),
        Err(errno) => failure(errno as c_int) as c_int,
    }
}

/// # Safety
/// Both vectors are readable arrays ending in a null pointer. The strings
/// and vectors must remain valid for this call.
#[no_mangle]
pub unsafe extern "C" fn fexecve(
    fd: c_int,
    argv: *const *const c_char,
    envp: *const *const c_char,
) -> c_int {
    status(unsafe { encode_c_arguments(argv, envp) }.and_then(|mut args| fexec_encoded(fd, args.encoded())))
}

/// Both vectors point to NUL-terminated arrays of C strings.
pub(crate) unsafe fn encode_c_arguments(
    argv: *const *const c_char,
    envp: *const *const c_char,
) -> Result<crate::exec::Arguments, u32> {
    let mut args = crate::exec::Arguments::new();
    unsafe {
        encode_c_vector(&mut args, 0, argv)?;
        encode_c_vector(&mut args, 1, envp)?;
    }
    Ok(args)
}

unsafe fn encode_c_vector(
    args: &mut Arguments, group: usize, vector: *const *const c_char,
) -> Result<(), u32> {
    if vector.is_null() {
        return Err(EFAULT as u32);
    }
    for i in 0..=MAX_STRINGS {
        let string = unsafe { vector.add(i).read() };
        if string.is_null() {
            break;
        }
        if i == MAX_STRINGS {
            return Err(E2BIG);
        }
        let bytes = unsafe { bounded_string(string, dcpu32_os_abi::EXEC_ARG_MAX, E2BIG) }?;
        args.push(group, bytes)?;
    }
    Ok(())
}

/// # Safety
/// The path, argv and caller environment must remain readable for this call.
/// The vector contains NUL-terminated strings and ends with a null pointer.
#[no_mangle]
pub unsafe extern "C" fn execv(path: *const c_char, argv: *const *const c_char) -> c_int {
    unsafe { execve(path, argv, inherited_environment()) }
}

/// # Safety
/// The file, argv and caller environment follow the contract of `execv`.
#[no_mangle]
pub unsafe extern "C" fn execvp(file: *const c_char, argv: *const *const c_char) -> c_int {
    status((|| {
        let file = unsafe { bounded_string(file, PATH_MAX, ENAMETOOLONG) }?;
        let mut args = unsafe { encode_c_arguments(argv, inherited_environment()) }?;
        let search = if file.contains(&b'/') { None } else { unsafe { caller_path() } };
        execvp_with_args(file, search, &mut args)
    })())
}

/// # Safety
/// The path and argument strings are readable and the list ends with a null
/// pointer. The caller environment must also remain readable.
#[no_mangle]
pub unsafe extern "C" fn execl(path: *const c_char, arg0: *const c_char, mut args: ...) -> c_int {
    unsafe { exec_list(path, arg0, &mut args, false, false) }
}

/// # Safety
/// The path and argument strings follow the contract of `execl`. An
/// environment pointer vector follows the terminating null pointer.
#[no_mangle]
pub unsafe extern "C" fn execle(path: *const c_char, arg0: *const c_char, mut args: ...) -> c_int {
    unsafe { exec_list(path, arg0, &mut args, true, false) }
}

/// # Safety
/// The file and argument strings follow the contract of `execl`.
#[no_mangle]
pub unsafe extern "C" fn execlp(file: *const c_char, arg0: *const c_char, mut args: ...) -> c_int {
    unsafe { exec_list(file, arg0, &mut args, false, true) }
}

unsafe fn exec_list(
    file: *const c_char, mut arg: *const c_char, list: &mut VaList<'_>,
    explicit_env: bool, search: bool,
) -> c_int {
    status((|| {
        let file = unsafe { bounded_string(file, PATH_MAX, ENAMETOOLONG) }?;
        let mut args = Arguments::new();
        while !arg.is_null() {
            args.push(0, unsafe { bounded_string(arg, dcpu32_os_abi::EXEC_ARG_MAX, E2BIG) }?)?;
            arg = unsafe { list.next_arg() };
        }
        let envp = if explicit_env {
            unsafe { list.next_arg::<*const *const c_char>() }
        } else {
            unsafe { inherited_environment() }
        };
        unsafe { encode_c_vector(&mut args, 1, envp)? };
        if search {
            let path = if file.contains(&b'/') { None } else { unsafe { caller_path() } };
            execvp_with_args(file, path, &mut args)
        } else {
            exec_encoded(file, args.encoded())
        }
    })())
}
