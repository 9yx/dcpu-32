//! System limits for the guest ABI.
mod path;
pub use path::*;
mod names;
pub use names::{confstr_selector, limit_constant, pathconf_selector, sysconf_selector};

use dcpu32_os_abi::{signal::{SIGNALS, SIGQUEUE_MAX, SIGRTMAX, SIGRTMIN}, vm::PAGE_SIZE, ARG_MAX, CHILD_MAX, CLK_TCK, IO_VECTOR_MAX, TIMER_MAX};

use crate::{descriptors::OPEN_MAX, pathname::SYMLOOP_MAX, EINVAL, NGROUPS_MAX};

pub(crate) const PTHREAD_STACK_MIN: usize = 16 * 1024;
pub const PTHREAD_KEYS_MAX: usize = 128;
pub const PTHREAD_DESTRUCTOR_ITERATIONS: usize = 4;
pub(crate) const ATEXIT_MAX: usize = 32;
pub(crate) const STREAM_MAX: usize = OPEN_MAX;
pub(crate) const DEFAULT_PATH: &[u8] = b"/bin:/usr/bin";
pub const CS_PATH: i32 = 1;
const CS_V7_ENV: i32 = 33;

/// Look up a configuration string without its terminating NUL.
pub fn confstr(name: i32) -> Result<Option<&'static [u8]>, u32> {
    match name {
        CS_PATH => Ok(Some(DEFAULT_PATH)),
        2..=CS_V7_ENV => Ok(None),
        _ => Err(EINVAL),
    }
}

/// Maximum hostname length, excluding its terminating NUL.
pub const HOST_NAME_MAX: usize = 255;
pub const LOGIN_NAME_MAX: usize = 256;
pub const EXPR_NEST_MAX: usize = 32;
pub const BC_BASE_MAX: u32 = 999;
pub const BC_DIM_MAX: u32 = 2048;
pub const BC_SCALE_MAX: u32 = 4096;
pub(crate) const MQ_OPEN_MAX: usize = 8;

// Selector numbers are part of the guest C ABI in <unistd.h>.
pub const SC_2_LOCALEDEF: i32 = 5;
pub const SC_ADVISORY_INFO: i32 = 9;
pub const SC_AIO_LISTIO_MAX: i32 = 10;
pub const SC_AIO_MAX: i32 = 11;
pub const SC_AIO_PRIO_DELTA_MAX: i32 = 12;
pub const SC_ARG_MAX: i32 = 13;
pub const SC_ASYNCHRONOUS_IO: i32 = 14;
pub const SC_ATEXIT_MAX: i32 = 15;
pub const SC_BARRIERS: i32 = 16;
pub const SC_BC_BASE_MAX: i32 = 17;
pub const SC_BC_DIM_MAX: i32 = 18;
pub const SC_BC_SCALE_MAX: i32 = 19;
pub const SC_CHILD_MAX: i32 = 21;
pub const SC_CLK_TCK: i32 = 22;
pub const SC_CLOCK_SELECTION: i32 = 23;
pub const SC_CPUTIME: i32 = 25;
pub const SC_DELAYTIMER_MAX: i32 = 26;
pub const SC_DEVICE_CONTROL: i32 = 27;
pub const SC_EXPR_NEST_MAX: i32 = 28;
pub const SC_FSYNC: i32 = 29;
pub const SC_HOST_NAME_MAX: i32 = 32;
pub const SC_IOV_MAX: i32 = 33;
pub const SC_JOB_CONTROL: i32 = 35;
pub const SC_MAPPED_FILES: i32 = 38;
pub const SC_MEMLOCK: i32 = 39;
pub const SC_MEMLOCK_RANGE: i32 = 40;
pub const SC_MEMORY_PROTECTION: i32 = 41;
pub const SC_MESSAGE_PASSING: i32 = 42;
pub const SC_MQ_OPEN_MAX: i32 = 44;
pub const SC_MQ_PRIO_MAX: i32 = 45;
pub const SC_LOGIN_NAME_MAX: i32 = 37;
pub const SC_MONOTONIC_CLOCK: i32 = 43;
pub const SC_NGROUPS_MAX: i32 = 46;
pub const SC_NPROCESSORS_CONF: i32 = 47;
pub const SC_NPROCESSORS_ONLN: i32 = 48;
pub const SC_NSIG: i32 = 49;
pub const SC_OPEN_MAX: i32 = 50;
pub const SC_PAGESIZE: i32 = 51;
pub const SC_PAGE_SIZE: i32 = SC_PAGESIZE;
pub const SC_PRIORITY_SCHEDULING: i32 = 53;
pub const SC_RE_DUP_MAX: i32 = 55;
pub const SC_READER_WRITER_LOCKS: i32 = 56;
pub const SC_REGEXP: i32 = 58;
pub const SC_RTSIG_MAX: i32 = 59;
pub const SC_SAVED_IDS: i32 = 60;
pub const SC_SEM_NSEMS_MAX: i32 = 61;
pub const SC_SEM_VALUE_MAX: i32 = 62;
pub const SC_SHARED_MEMORY_OBJECTS: i32 = 64;
pub const SC_SIGQUEUE_MAX: i32 = 66;
pub const SC_SPAWN: i32 = 67;
pub const SC_SPIN_LOCKS: i32 = 68;
pub const SC_SS_REPL_MAX: i32 = 70;
pub const SC_STREAM_MAX: i32 = 71;
pub const SC_SYMLOOP_MAX: i32 = 72;
pub const SC_SYNCHRONIZED_IO: i32 = 73;
pub const SC_THREAD_DESTRUCTOR_ITERATIONS: i32 = 77;
pub const SC_THREAD_ATTR_STACKADDR: i32 = 74;
pub const SC_THREAD_ATTR_STACKSIZE: i32 = 75;
pub const SC_THREAD_CPUTIME: i32 = 76;
pub const SC_THREAD_PRIO_INHERIT: i32 = 79;
pub const SC_THREAD_PRIO_PROTECT: i32 = 80;
pub const SC_THREAD_PRIORITY_SCHEDULING: i32 = 81;
pub const SC_THREAD_PROCESS_SHARED: i32 = 82;
pub const SC_THREAD_ROBUST_PRIO_INHERIT: i32 = 83;
pub const SC_THREAD_ROBUST_PRIO_PROTECT: i32 = 84;
pub const SC_THREAD_STACK_MIN: i32 = 87;
pub const SC_THREAD_KEYS_MAX: i32 = 78;
pub const SC_THREADS: i32 = 89;
pub const SC_TIMEOUTS: i32 = 90;
pub const SC_TIMER_MAX: i32 = 91;
pub const SC_TIMERS: i32 = 92;
pub const SC_TTY_NAME_MAX: i32 = 93;
pub const SC_TYPED_MEMORY_OBJECTS: i32 = 94;
pub const SC_TZNAME_MAX: i32 = 95;
pub const SC_VERSION: i32 = 104;
pub const SC_XOPEN_CRYPT: i32 = 105;
pub const SC_XOPEN_SHM: i32 = 109;
pub const SC_XOPEN_VERSION: i32 = 112;
pub const SEM_VALUE_MAX: u32 = i32::MAX as u32;

/// Look up a guest limit or feature. A recognized query without an
/// available value returns `Ok(None)`. Invalid selector numbers return EINVAL.
pub fn sysconf(name: i32) -> Result<Option<i32>, u32> {
    let value = match name {
        SC_AIO_LISTIO_MAX | SC_AIO_MAX => crate::aio::LIST_MAX,
        SC_AIO_PRIO_DELTA_MAX => crate::aio::PRIO_DELTA_MAX as usize,
        SC_ARG_MAX => ARG_MAX,
        SC_ATEXIT_MAX => ATEXIT_MAX,
        SC_BC_BASE_MAX => BC_BASE_MAX as usize,
        SC_BC_DIM_MAX => BC_DIM_MAX as usize,
        SC_BC_SCALE_MAX => BC_SCALE_MAX as usize,
        SC_CHILD_MAX => CHILD_MAX,
        SC_CLK_TCK => CLK_TCK,
        SC_DELAYTIMER_MAX => i32::MAX as usize,
        SC_EXPR_NEST_MAX => EXPR_NEST_MAX,
        SC_THREAD_DESTRUCTOR_ITERATIONS => PTHREAD_DESTRUCTOR_ITERATIONS,
        SC_THREAD_STACK_MIN => PTHREAD_STACK_MIN,
        SC_THREAD_KEYS_MAX => PTHREAD_KEYS_MAX,
        SC_TIMER_MAX => TIMER_MAX,
        SC_HOST_NAME_MAX => HOST_NAME_MAX,
        SC_IOV_MAX => IO_VECTOR_MAX,
        SC_LOGIN_NAME_MAX => LOGIN_NAME_MAX,
        SC_JOB_CONTROL | SC_SAVED_IDS | SC_REGEXP | SC_NPROCESSORS_CONF | SC_NPROCESSORS_ONLN
        | SC_XOPEN_CRYPT | SC_XOPEN_SHM => 1,
        SC_SPIN_LOCKS | SC_BARRIERS | SC_CPUTIME | SC_FSYNC | SC_MONOTONIC_CLOCK | SC_MEMLOCK | SC_MEMLOCK_RANGE
        | SC_SHARED_MEMORY_OBJECTS | SC_THREAD_ATTR_STACKADDR | SC_THREAD_ATTR_STACKSIZE
        | SC_READER_WRITER_LOCKS | SC_PRIORITY_SCHEDULING | SC_THREAD_PRIORITY_SCHEDULING
        | SC_THREADS | SC_THREAD_CPUTIME | SC_THREAD_PROCESS_SHARED | SC_DEVICE_CONTROL
        | SC_THREAD_PRIO_INHERIT | SC_THREAD_ROBUST_PRIO_INHERIT
        | SC_THREAD_PRIO_PROTECT | SC_THREAD_ROBUST_PRIO_PROTECT | SC_ADVISORY_INFO
        | SC_ASYNCHRONOUS_IO | SC_2_LOCALEDEF | SC_MESSAGE_PASSING | SC_SPAWN
        | SC_SYNCHRONIZED_IO | SC_TYPED_MEMORY_OBJECTS | SC_CLOCK_SELECTION | SC_TIMEOUTS | SC_TIMERS
        | SC_MAPPED_FILES | SC_MEMORY_PROTECTION => 202405,
        SC_MQ_OPEN_MAX => MQ_OPEN_MAX,
        SC_MQ_PRIO_MAX => crate::named_message_queue::PRIORITY_MAX as usize,
        SC_NGROUPS_MAX => NGROUPS_MAX,
        SC_NSIG => SIGNALS + 1,
        #[cfg(target_arch = "dcpu32")]
        SC_OPEN_MAX => crate::resource::getrlimit(crate::resource::RLIMIT_NOFILE)?.rlim_cur as usize,
        #[cfg(not(target_arch = "dcpu32"))]
        SC_OPEN_MAX => OPEN_MAX,
        SC_PAGESIZE => PAGE_SIZE as usize,
        SC_RE_DUP_MAX => usize::from(crate::regex::RE_DUP_MAX),
        SC_RTSIG_MAX => (SIGRTMAX - SIGRTMIN + 1) as usize,
        SC_SEM_NSEMS_MAX => crate::tmpfs::SEMAPHORES,
        SC_SEM_VALUE_MAX => SEM_VALUE_MAX as usize,
        SC_SIGQUEUE_MAX => SIGQUEUE_MAX,
        SC_SS_REPL_MAX => dcpu32_os_abi::process::SS_REPL_MAX as usize,
        SC_STREAM_MAX => STREAM_MAX,
        SC_SYMLOOP_MAX => SYMLOOP_MAX,
        SC_TTY_NAME_MAX => crate::TTY_NAME_MAX,
        SC_TZNAME_MAX => crate::calendar::TZNAME_MAX,
        1..=SC_XOPEN_VERSION => return Ok(None),
        _ => return Err(EINVAL),
    };
    Ok(Some(value as i32))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configuration_names_resolve_to_their_abi_selectors() {
        assert_eq!(sysconf_selector(b"PAGE_SIZE"), Some(SC_PAGESIZE));
        assert_eq!(sysconf_selector(b"_POSIX_THREADS"), Some(SC_THREADS));
        assert_eq!(sysconf(SC_THREADS), Ok(Some(202405)));
        assert_eq!(sysconf_selector(b"_POSIX_CPUTIME"), Some(SC_CPUTIME));
        assert_eq!(sysconf(SC_CPUTIME), Ok(Some(202405)));
        assert_eq!(sysconf_selector(b"SS_REPL_MAX"), Some(SC_SS_REPL_MAX));
        assert_eq!(sysconf(SC_SS_REPL_MAX), Ok(Some(dcpu32_os_abi::process::SS_REPL_MAX as i32)));
        for (name, selector) in [
            (b"_POSIX_PRIORITY_SCHEDULING".as_slice(), SC_PRIORITY_SCHEDULING),
            (b"_POSIX2_LOCALEDEF", SC_2_LOCALEDEF),
            (b"POSIX2_LOCALEDEF", SC_2_LOCALEDEF),
            (b"_POSIX_ADVISORY_INFO", SC_ADVISORY_INFO),
            (b"_POSIX_ASYNCHRONOUS_IO", SC_ASYNCHRONOUS_IO),
            (b"_POSIX_CLOCK_SELECTION", SC_CLOCK_SELECTION),
            (b"_POSIX_TIMEOUTS", SC_TIMEOUTS),
            (b"_POSIX_TIMERS", SC_TIMERS),
            (b"_POSIX_MAPPED_FILES", SC_MAPPED_FILES),
            (b"_POSIX_MEMORY_PROTECTION", SC_MEMORY_PROTECTION),
            (b"_POSIX_MESSAGE_PASSING", SC_MESSAGE_PASSING),
            (b"_POSIX_SPAWN", SC_SPAWN),
            (b"_POSIX_SYNCHRONIZED_IO", SC_SYNCHRONIZED_IO),
            (b"_POSIX_TYPED_MEMORY_OBJECTS", SC_TYPED_MEMORY_OBJECTS),
            (b"_POSIX_THREAD_PRIORITY_SCHEDULING", SC_THREAD_PRIORITY_SCHEDULING),
            (b"_POSIX_THREAD_CPUTIME", SC_THREAD_CPUTIME),
            (b"_POSIX_THREAD_PROCESS_SHARED", SC_THREAD_PROCESS_SHARED),
        ] {
            assert_eq!(sysconf_selector(name), Some(selector));
            assert_eq!(sysconf(selector), Ok(Some(202405)));
        }
        assert_eq!(sysconf_selector(b"_POSIX_FSYNC"), Some(SC_FSYNC));
        assert_eq!(sysconf(SC_FSYNC), Ok(Some(202405)));
        assert_eq!(sysconf(SC_AIO_MAX), Ok(Some(crate::aio::LIST_MAX as i32)));
        assert_eq!(sysconf(SC_AIO_LISTIO_MAX), sysconf(SC_AIO_MAX));
        assert_eq!(sysconf(SC_AIO_PRIO_DELTA_MAX), Ok(Some(0)));
        assert_eq!(sysconf_selector(b"MQ_OPEN_MAX"), Some(SC_MQ_OPEN_MAX));
        assert_eq!(sysconf(SC_MQ_OPEN_MAX), Ok(Some(MQ_OPEN_MAX as i32)));
        assert_eq!(sysconf_selector(b"MQ_PRIO_MAX"), Some(SC_MQ_PRIO_MAX));
        assert_eq!(sysconf(SC_MQ_PRIO_MAX), Ok(Some(crate::named_message_queue::PRIORITY_MAX as i32)));
        assert_eq!(pathconf_selector(b"_POSIX_ASYNC_IO"), Some(PC_ASYNC_IO));
        assert_eq!(sysconf_selector(b"_XOPEN_VERSION"), Some(SC_XOPEN_VERSION));
        assert_eq!(sysconf_selector(b"_XOPEN_CRYPT"), Some(SC_XOPEN_CRYPT));
        assert_eq!(sysconf(SC_XOPEN_CRYPT), Ok(Some(1)));
        assert_eq!(sysconf_selector(b"_XOPEN_SHM"), Some(SC_XOPEN_SHM));
        assert_eq!(sysconf(SC_XOPEN_SHM), Ok(Some(1)));
        assert_eq!(sysconf_selector(b"POSIX2_C_BIND"), Some(1));
        assert_eq!(sysconf_selector(b"HOST_NAME_MAX"), Some(SC_HOST_NAME_MAX));
        assert_eq!(sysconf(SC_HOST_NAME_MAX), Ok(Some(HOST_NAME_MAX as i32)));
        assert_eq!(sysconf_selector(b"TTY_NAME_MAX"), Some(SC_TTY_NAME_MAX));
        assert_eq!(sysconf(SC_TTY_NAME_MAX), Ok(Some(crate::TTY_NAME_MAX as i32)));
        assert_eq!(pathconf_selector(b"_POSIX2_SYMLINKS"), Some(PC_2_SYMLINKS));
        assert_eq!(pathconf_selector(b"_POSIX_SYNC_IO"), Some(PC_SYNC_IO));
        assert_eq!(pathconf_selector(b"_PC_SYNC_IO"), Some(PC_SYNC_IO));
        assert_eq!(pathconf_selector(b"TEXTDOMAIN_MAX"), Some(PC_TEXTDOMAIN_MAX));
        assert_eq!(pathconf_selector(b"_PC_TEXTDOMAIN_MAX"), Some(PC_TEXTDOMAIN_MAX));
        assert_eq!(pathconf_selector(b"POSIX_ALLOC_SIZE_MIN"), Some(PC_ALLOC_SIZE_MIN));
        assert_eq!(pathconf_selector(b"_PC_ALLOC_SIZE_MIN"), Some(PC_ALLOC_SIZE_MIN));
        for (name, selector) in [
            (b"POSIX_REC_INCR_XFER_SIZE".as_slice(), PC_REC_INCR_XFER_SIZE),
            (b"POSIX_REC_MAX_XFER_SIZE", PC_REC_MAX_XFER_SIZE),
            (b"POSIX_REC_MIN_XFER_SIZE", PC_REC_MIN_XFER_SIZE),
            (b"POSIX_REC_XFER_ALIGN", PC_REC_XFER_ALIGN),
        ] {
            assert_eq!(pathconf_selector(name), Some(selector));
        }
        assert_eq!(limit_constant(b"POSIX2_LINE_MAX"), Some(2048));
        assert_eq!(limit_constant(b"RE_DUP_MAX"), Some(i32::from(crate::regex::RE_DUP_MAX)));
        assert_eq!(sysconf(SC_RE_DUP_MAX), Ok(limit_constant(b"RE_DUP_MAX")));
        assert_eq!(sysconf_selector(b"_POSIX_REGEXP"), Some(SC_REGEXP));
        assert_eq!(sysconf(SC_REGEXP), Ok(Some(1)));
        assert_eq!(limit_constant(b"EXPR_NEST_MAX"), Some(EXPR_NEST_MAX as i32));
        assert_eq!(sysconf_selector(b"EXPR_NEST_MAX"), Some(SC_EXPR_NEST_MAX));
        assert_eq!(sysconf(SC_EXPR_NEST_MAX), Ok(Some(EXPR_NEST_MAX as i32)));
        assert_eq!(confstr_selector(b"PATH"), Some(CS_PATH));
        assert_eq!(confstr_selector(b"V7_ENV"), Some(CS_V7_ENV));
        assert_eq!(confstr(CS_PATH), Ok(Some(DEFAULT_PATH)));
        assert_eq!(confstr(CS_V7_ENV), Ok(None));
        assert_eq!(confstr(CS_V7_ENV + 1), Err(EINVAL));
    }

    #[test]
    fn c_and_rust_selectors_agree() {
        let header = include_str!("../include/unistd.h");
        for (name, number) in [
            ("ADVISORY_INFO", SC_ADVISORY_INFO),
            ("AIO_LISTIO_MAX", SC_AIO_LISTIO_MAX),
            ("AIO_MAX", SC_AIO_MAX),
            ("AIO_PRIO_DELTA_MAX", SC_AIO_PRIO_DELTA_MAX),
            ("ARG_MAX", SC_ARG_MAX),
            ("ASYNCHRONOUS_IO", SC_ASYNCHRONOUS_IO),
            ("ATEXIT_MAX", SC_ATEXIT_MAX),
            ("BC_BASE_MAX", SC_BC_BASE_MAX),
            ("BC_DIM_MAX", SC_BC_DIM_MAX),
            ("BC_SCALE_MAX", SC_BC_SCALE_MAX),
            ("CHILD_MAX", SC_CHILD_MAX),
            ("CLK_TCK", SC_CLK_TCK),
            ("CLOCK_SELECTION", SC_CLOCK_SELECTION),
            ("CPUTIME", SC_CPUTIME),
            ("FSYNC", SC_FSYNC),
            ("HOST_NAME_MAX", SC_HOST_NAME_MAX),
            ("IOV_MAX", SC_IOV_MAX),
            ("JOB_CONTROL", SC_JOB_CONTROL),
            ("MAPPED_FILES", SC_MAPPED_FILES),
            ("MEMLOCK", SC_MEMLOCK),
            ("MEMLOCK_RANGE", SC_MEMLOCK_RANGE),
            ("MEMORY_PROTECTION", SC_MEMORY_PROTECTION),
            ("MESSAGE_PASSING", SC_MESSAGE_PASSING),
            ("MQ_OPEN_MAX", SC_MQ_OPEN_MAX),
            ("MQ_PRIO_MAX", SC_MQ_PRIO_MAX),
            ("LOGIN_NAME_MAX", SC_LOGIN_NAME_MAX),
            ("MONOTONIC_CLOCK", SC_MONOTONIC_CLOCK),
            ("NGROUPS_MAX", SC_NGROUPS_MAX),
            ("NPROCESSORS_CONF", SC_NPROCESSORS_CONF),
            ("NPROCESSORS_ONLN", SC_NPROCESSORS_ONLN),
            ("NSIG", SC_NSIG),
            ("OPEN_MAX", SC_OPEN_MAX),
            ("PAGESIZE", SC_PAGESIZE),
            ("PRIORITY_SCHEDULING", SC_PRIORITY_SCHEDULING),
            ("RE_DUP_MAX", SC_RE_DUP_MAX),
            ("REGEXP", SC_REGEXP),
            ("RTSIG_MAX", SC_RTSIG_MAX),
            ("SAVED_IDS", SC_SAVED_IDS),
            ("SHARED_MEMORY_OBJECTS", SC_SHARED_MEMORY_OBJECTS),
            ("SIGQUEUE_MAX", SC_SIGQUEUE_MAX),
            ("SPAWN", SC_SPAWN),
            ("SS_REPL_MAX", SC_SS_REPL_MAX),
            ("STREAM_MAX", SC_STREAM_MAX),
            ("SYMLOOP_MAX", SC_SYMLOOP_MAX),
            ("SYNCHRONIZED_IO", SC_SYNCHRONIZED_IO),
            ("THREAD_CPUTIME", SC_THREAD_CPUTIME),
            ("THREAD_PRIORITY_SCHEDULING", SC_THREAD_PRIORITY_SCHEDULING),
            ("THREADS", SC_THREADS),
            ("TIMEOUTS", SC_TIMEOUTS),
            ("TIMERS", SC_TIMERS),
            ("TTY_NAME_MAX", SC_TTY_NAME_MAX),
            ("TYPED_MEMORY_OBJECTS", SC_TYPED_MEMORY_OBJECTS),
            ("TZNAME_MAX", SC_TZNAME_MAX),
            ("VERSION", SC_VERSION),
            ("XOPEN_CRYPT", SC_XOPEN_CRYPT),
            ("XOPEN_SHM", SC_XOPEN_SHM),
            ("XOPEN_VERSION", SC_XOPEN_VERSION),
        ] {
            let value = header.lines().find_map(|line| {
                line.strip_prefix("#define _SC_")?
                    .strip_prefix(name)?
                    .strip_prefix(' ')?
                    .parse::<i32>().ok()
            });
            assert_eq!(value, Some(number), "{name}");
        }
        assert!(header.lines().any(|line| line == "#define _XOPEN_SHM 1"));
        assert!(header.lines().any(|line| line == "#define _SC_PAGE_SIZE _SC_PAGESIZE"));
        let stdio = include_str!("../include/stdio.h");
        let maximum = stdio.lines().find_map(|line| {
            line.strip_prefix("#define FOPEN_MAX ")?.parse::<usize>().ok()
        });
        assert_eq!(maximum, Some(STREAM_MAX));
        assert!(stdio.lines().any(|line| {
            line.strip_prefix("#define L_ctermid ").and_then(|value| value.parse().ok())
                == Some(crate::L_CTERMID)
        }));
        for (prefix, value) in [
            ("#define L_tmpnam ", crate::temporary::L_TMPNAM),
            ("#define TMP_MAX ", crate::temporary::TMP_MAX),
        ] {
            assert!(stdio.lines().any(|line| {
                line.strip_prefix(prefix).and_then(|value| value.parse::<usize>().ok()) == Some(value)
            }));
        }
        let limits = include_str!("../include/limits.h");
        let maximum = limits.lines().find_map(|line| {
            line.strip_prefix("#define ARG_MAX ")?.parse::<usize>().ok()
        });
        assert_eq!(maximum, Some(ARG_MAX));
        let maximum = limits.lines().find_map(|line| {
            line.strip_prefix("#define CHILD_MAX ")?.parse::<usize>().ok()
        });
        assert_eq!(maximum, Some(CHILD_MAX));
        assert_eq!(limit_constant(b"HOST_NAME_MAX"), Some(HOST_NAME_MAX as i32));
        assert_eq!(limit_constant(b"MQ_OPEN_MAX"), Some(MQ_OPEN_MAX as i32));
        for (name, selector, limit) in [
            (b"BC_BASE_MAX".as_slice(), SC_BC_BASE_MAX, BC_BASE_MAX),
            (b"BC_DIM_MAX", SC_BC_DIM_MAX, BC_DIM_MAX),
            (b"BC_SCALE_MAX", SC_BC_SCALE_MAX, BC_SCALE_MAX),
        ] {
            assert_eq!(sysconf_selector(name), Some(selector));
            assert_eq!(limit_constant(name), Some(limit as i32));
            assert_eq!(sysconf(selector), Ok(Some(limit as i32)));
        }
        assert_eq!(limit_constant(b"TZNAME_MAX"), Some(crate::calendar::TZNAME_MAX as i32));
        assert_eq!(limit_constant(b"TTY_NAME_MAX"), Some(crate::TTY_NAME_MAX as i32));

        let mut selectors = [false; SC_XOPEN_VERSION as usize + 1];
        for line in header.lines().filter_map(|line| line.strip_prefix("#define _SC_")) {
            let (name, value) = line.split_once(' ').unwrap();
            if name != "PAGE_SIZE" {
                let index = value.parse::<usize>().unwrap();
                assert!(!core::mem::replace(&mut selectors[index], true));
            }
        }
        assert!(!selectors[0]);
        assert!(selectors[1..].iter().all(|&defined| defined));
    }

    #[test]
    fn unavailable_values_are_distinct_from_invalid_selectors() {
        assert_eq!(sysconf(SC_VERSION), Ok(None));
        assert_eq!(sysconf(SC_XOPEN_VERSION), Ok(None));
        assert_eq!(sysconf(0), Err(EINVAL));
        assert_eq!(sysconf(SC_XOPEN_VERSION + 1), Err(EINVAL));
    }
}
