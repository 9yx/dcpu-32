//! C bindings for the guest's `<spawn.h>`.
use super::{spawn, validate_flags, Attributes, FileActions, DEFAULT_PATH};
use crate::{
    ffi::{bounded_string, caller_path, encode_c_arguments},
    process::{SchedParam, SCHED_FIFO, SCHED_OTHER, SCHED_RR, SCHED_SPORADIC},
    signal::SigSet,
    EINVAL, ENAMETOOLONG, PATH_MAX,
};
use core::ffi::{c_char, c_int, c_short};
use dcpu32_os_abi::process::SCHED_RT_MAX;

pub use crate::ffi::environ;

fn status(result: Result<(), u32>) -> c_int {
    result.err().unwrap_or(0) as c_int
}

macro_rules! lifecycle {
    ($ty:ty, $init:ident, $destroy:ident) => {
        /// # Safety
        /// The caller supplies aligned writable storage for this object.
        #[no_mangle]
        pub unsafe extern "C" fn $init(out: *mut $ty) -> c_int {
            unsafe { out.write(<$ty>::default()) };
            0
        }

        /// # Safety
        /// The caller supplies an initialized object and stops using it after this call.
        #[no_mangle]
        pub unsafe extern "C" fn $destroy(_object: *mut $ty) -> c_int {
            // Both objects own all their storage.
            0
        }
    };
}

lifecycle!(FileActions, posix_spawn_file_actions_init, posix_spawn_file_actions_destroy);
lifecycle!(Attributes, posix_spawnattr_init, posix_spawnattr_destroy);

/// # Safety
/// The actions object must be initialized and writable.
#[no_mangle]
pub unsafe extern "C" fn posix_spawn_file_actions_addclose(actions: *mut FileActions, fd: c_int) -> c_int {
    status(unsafe { &mut *actions }.add_close(fd))
}

/// # Safety
/// The actions object must be initialized and writable.
#[no_mangle]
pub unsafe extern "C" fn posix_spawn_file_actions_adddup2(
    actions: *mut FileActions, fd: c_int, target: c_int,
) -> c_int {
    status(unsafe { &mut *actions }.add_dup2(fd, target))
}

/// # Safety
/// The actions object must be initialized and writable. The path is a C string.
#[no_mangle]
pub unsafe extern "C" fn posix_spawn_file_actions_addopen(
    actions: *mut FileActions, fd: c_int, path: *const c_char, flags: c_int, mode: u32,
) -> c_int {
    status(unsafe { bounded_string(path, PATH_MAX, ENAMETOOLONG) }
        .and_then(|path| unsafe { &mut *actions }.add_open(fd, path, flags as u32, mode)))
}

/// # Safety
/// The actions object must be initialized and writable. The path is a C string.
#[no_mangle]
pub unsafe extern "C" fn posix_spawn_file_actions_addchdir(
    actions: *mut FileActions, path: *const c_char,
) -> c_int {
    status(unsafe { bounded_string(path, PATH_MAX, ENAMETOOLONG) }
        .and_then(|path| unsafe { &mut *actions }.add_chdir(path)))
}

/// # Safety
/// The actions object must be initialized and writable.
#[no_mangle]
pub unsafe extern "C" fn posix_spawn_file_actions_addfchdir(actions: *mut FileActions, fd: c_int) -> c_int {
    status(unsafe { &mut *actions }.add_fchdir(fd))
}

macro_rules! attribute {
    ($field:ident, $ty:ty, $get:ident, $set:ident) => {
        /// # Safety
        /// The attribute object is initialized and the output is writable.
        #[no_mangle]
        pub unsafe extern "C" fn $get(attrs: *const Attributes, out: *mut $ty) -> c_int {
            unsafe { out.write((*attrs).$field) };
            0
        }

        /// # Safety
        /// The attribute object is initialized and writable.
        #[no_mangle]
        pub unsafe extern "C" fn $set(attrs: *mut Attributes, value: $ty) -> c_int {
            unsafe { (*attrs).$field = value };
            0
        }
    };
}

attribute!(group, c_int, posix_spawnattr_getpgroup, posix_spawnattr_setpgroup);

macro_rules! signal_attribute {
    ($field:ident, $get:ident, $set:ident) => {
        /// # Safety
        /// The attribute object is initialized and the output is writable.
        #[no_mangle]
        pub unsafe extern "C" fn $get(attrs: *const Attributes, out: *mut SigSet) -> c_int {
            unsafe { out.write((*attrs).$field) };
            0
        }

        /// # Safety
        /// The attribute object is initialized and writable. The signal set is readable.
        #[no_mangle]
        pub unsafe extern "C" fn $set(attrs: *mut Attributes, value: *const SigSet) -> c_int {
            unsafe { (*attrs).$field = value.read() };
            0
        }
    };
}

signal_attribute!(signal_default, posix_spawnattr_getsigdefault, posix_spawnattr_setsigdefault);
signal_attribute!(signal_mask, posix_spawnattr_getsigmask, posix_spawnattr_setsigmask);

/// # Safety
/// The attribute object is initialized and the output is writable.
#[no_mangle]
pub unsafe extern "C" fn posix_spawnattr_getflags(attrs: *const Attributes, out: *mut c_short) -> c_int {
    unsafe { out.write((*attrs).flags as c_short) };
    0
}

/// # Safety
/// The attribute object is initialized and writable.
#[no_mangle]
pub unsafe extern "C" fn posix_spawnattr_setflags(attrs: *mut Attributes, flags: c_short) -> c_int {
    status(validate_flags(flags as u32).map(|()| unsafe { (*attrs).flags = flags as u32 }))
}

/// # Safety
/// The attribute object is initialized and the output is writable.
#[no_mangle]
pub unsafe extern "C" fn posix_spawnattr_getschedpolicy(attrs: *const Attributes, out: *mut c_int) -> c_int {
    unsafe { out.write((*attrs).sched_policy) };
    0
}

/// # Safety
/// The attribute object is initialized and writable.
#[no_mangle]
pub unsafe extern "C" fn posix_spawnattr_setschedpolicy(attrs: *mut Attributes, policy: c_int) -> c_int {
    if !matches!(policy, SCHED_OTHER | SCHED_FIFO | SCHED_RR | SCHED_SPORADIC) { return EINVAL as c_int; }
    unsafe { (*attrs).sched_policy = policy };
    0
}

/// # Safety
/// The attribute object is initialized and the output is writable.
#[no_mangle]
pub unsafe extern "C" fn posix_spawnattr_getschedparam(attrs: *const Attributes, out: *mut SchedParam) -> c_int {
    unsafe { out.write((*attrs).sched_param) };
    0
}

/// # Safety
/// The attribute object is initialized and writable. The parameters are readable.
#[no_mangle]
pub unsafe extern "C" fn posix_spawnattr_setschedparam(attrs: *mut Attributes, param: *const SchedParam) -> c_int {
    let param = unsafe { SchedParam::read_for_policy(param, (*attrs).sched_policy) };
    if !(0..=SCHED_RT_MAX).contains(&param.sched_priority) { return EINVAL as c_int; }
    unsafe { (*attrs).sched_param = param };
    0
}

macro_rules! spawn_entry {
    ($name:ident, $search:expr) => {
        /// # Safety
        /// Non-null objects must be initialized and `pid` writable. The file is
        /// a C string and both vectors are null-terminated arrays of C strings.
        #[no_mangle]
        pub unsafe extern "C" fn $name(
            pid: *mut c_int,
            file: *const c_char,
            actions: *const FileActions,
            attrs: *const Attributes,
            argv: *const *const c_char,
            envp: *const *const c_char,
        ) -> c_int {
            let result = (|| {
                let file = unsafe { bounded_string(file, PATH_MAX, ENAMETOOLONG) }?;
                let mut args = unsafe { encode_c_arguments(argv, envp) }?;
                let path = if $search && !file.contains(&b'/') {
                    Some(unsafe { caller_path() }.unwrap_or(DEFAULT_PATH))
                } else {
                    None
                };
                spawn(file, path, unsafe { actions.as_ref() }, unsafe { attrs.as_ref() }, &mut args)
            })();
            match result {
                Ok(child) => {
                    if !pid.is_null() {
                        unsafe { pid.write(child) };
                    }
                    0
                }
                Err(errno) => errno as c_int,
            }
        }
    };
}

spawn_entry!(posix_spawn, false);
spawn_entry!(posix_spawnp, true);

const _: () = assert!(core::mem::size_of::<Attributes>() == 72 && core::mem::align_of::<Attributes>() == 8);
const _: () = assert!(core::mem::size_of::<FileActions>() == 4872);
