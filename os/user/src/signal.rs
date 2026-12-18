//! POSIX signal delivery, actions and masks.
use core::ffi::CStr;
use crate::{transport::invoke, EINTR, EINVAL};
use dcpu32_os_abi::signal::{KILL, SIGNAL_MASK, SIGACTION, SIGMASK, SIGPENDING};
pub use dcpu32_os_abi::signal::{
    CLD_CONTINUED, CLD_DUMPED, CLD_EXITED, CLD_KILLED, CLD_STOPPED, CLD_TRAPPED,
    BUS_ADRALN, BUS_ADRERR, ILL_ILLOPC, ILL_PRVOPC, SEGV_ACCERR, SEGV_MAPERR,
    MINSIGSTKSZ, SA_ONSTACK, SA_SIGINFO, SIGQUEUE_MAX, SIGRTMAX, SIGRTMIN, SIGSTKSZ, SI_KERNEL,
    SI_ASYNCIO, SI_MESGQ, SI_QUEUE, SI_TIMER, SI_USER, SS_DISABLE, SS_ONSTACK,
    signal_bit, SA_NOCLDSTOP, SA_NOCLDWAIT, SA_NODEFER, SA_RESETHAND, SA_RESTART, SIGABRT, SIGALRM, SIGBUS, SIGFPE, SIGHUP,
    SIGCHLD, SIGCONT, SIGILL, SIGINT, SIGKILL, SIGPIPE, SIGQUIT, SIGSEGV, SIGSTOP, SIGTERM, SIGTRAP, SIGTSTP, SIGTTIN, SIGTTOU, SIGUSR1, SIGUSR2, SIGWINCH,
    SIGSYS, SIGXCPU, SIGXFSZ, SIG_BLOCK, SIG_SETMASK, SIG_UNBLOCK,
};
use dcpu32_os_abi::signal::{SIGRAISE, SIGRETURN, SIGSUSPEND, SIGWAIT, SIG_DFL, SIG_IGN, SIG_QUERY};

pub type SigSet = u32;

/// Maximum size of a signal name, including its terminating null byte.
pub const SIG2STR_MAX: usize = b"RTMIN+6\0".len();

// In ABI signal-number order, starting at SIGHUP (1).
const SIGNAL_NAMES: [&CStr; SIGRTMAX as usize] = [
    c"HUP", c"INT", c"QUIT", c"ILL", c"TRAP", c"ABRT", c"BUS", c"FPE",
    c"KILL", c"USR1", c"SEGV", c"USR2", c"PIPE", c"ALRM", c"TERM", c"STOP",
    c"CONT", c"CHLD", c"TSTP", c"TTIN", c"TTOU", c"XCPU", c"XFSZ", c"WINCH",
    c"RTMIN", c"RTMIN+1", c"RTMIN+2", c"RTMIN+3", c"RTMIN+4", c"RTMIN+5",
    c"RTMIN+6", c"RTMAX",
];

/// Return the POSIX name without the SIG prefix.
pub fn signal_name(number: i32) -> Option<&'static CStr> {
    signal_bit(number)?;
    Some(SIGNAL_NAMES[(number - 1) as usize])
}

/// Read a POSIX signal name or decimal signal number.
pub fn signal_number(name: &[u8]) -> Option<i32> {
    if let Some(index) = SIGNAL_NAMES.iter().position(|label| label.to_bytes() == name) {
        return Some(index as i32 + 1);
    }
    let number = if let Some(offset) = name.strip_prefix(b"RTMIN+") {
        SIGRTMIN + realtime_offset(offset)?
    } else if let Some(offset) = name.strip_prefix(b"RTMAX-") {
        SIGRTMAX - realtime_offset(offset)?
    } else {
        decimal_signal(name)?
    };
    signal_bit(number).map(|_| number)
}

fn realtime_offset(bytes: &[u8]) -> Option<i32> {
    decimal_signal(bytes).filter(|offset| (1..SIGRTMAX - SIGRTMIN).contains(offset))
}

fn decimal_signal(bytes: &[u8]) -> Option<i32> {
    if bytes.iter().all(u8::is_ascii_digit) {
        core::str::from_utf8(bytes).ok()?.parse().ok()
    } else {
        None
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union SigValue {
    pub sival_int: i32,
    pub sival_ptr: *mut core::ffi::c_void,
}

#[repr(C)]
pub struct SigInfo {
    pub si_signo: i32,
    pub si_code: i32,
    pub si_errno: i32,
    pub si_pid: i32,
    pub si_uid: u32,
    pub si_addr: *mut core::ffi::c_void,
    pub si_status: i32,
    pub si_value: SigValue,
}

impl SigInfo {
    pub const EMPTY: Self = Self {
        si_signo: 0,
        si_code: 0,
        si_errno: 0,
        si_pid: 0,
        si_uid: 0,
        si_addr: core::ptr::null_mut(),
        si_status: 0,
        si_value: SigValue { sival_ptr: core::ptr::null_mut() },
    };
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SignalStack {
    pub ss_sp: *mut core::ffi::c_void,
    pub ss_size: usize,
    pub ss_flags: i32,
}

impl SignalStack {
    pub const DISABLED: Self = Self { ss_sp: core::ptr::null_mut(), ss_size: 0, ss_flags: SS_DISABLE };
}

#[cfg(target_arch="dcpu32")]
#[repr(C)]
pub struct MachineContext {
    pub regs: [u32; 16],
    pub pc: u32,
}

#[cfg(target_arch="dcpu32")]
#[repr(C)]
pub struct UContext {
    pub uc_link: *mut UContext,
    pub uc_sigmask: SigSet,
    pub uc_stack: SignalStack,
    pub uc_mcontext: MachineContext,
}

#[cfg(target_arch="dcpu32")]
const _: () = assert!(core::mem::size_of::<SigInfo>() == dcpu32_os_abi::signal::SIGINFO_BYTES as usize);
#[cfg(target_arch="dcpu32")]
const _: () = assert!(core::mem::size_of::<UContext>() == dcpu32_os_abi::signal::UCONTEXT_BYTES as usize);

#[derive(Clone, Copy)]
#[repr(C)]
pub struct SigAction {
    pub(crate) handler: usize,
    pub mask: SigSet,
    pub flags: u32,
}

impl SigAction {
    pub const DEFAULT: Self = Self { handler: SIG_DFL as usize, mask: 0, flags: 0 };
    pub const IGNORE: Self = Self { handler: SIG_IGN as usize, mask: 0, flags: 0 };

    pub fn handler(handler: extern "C" fn(i32), mask: SigSet, flags: u32) -> Self {
        Self { handler: handler as usize, mask, flags: flags & !SA_SIGINFO }
    }

#[cfg(target_arch="dcpu32")]
    pub fn with_info(
        handler: unsafe extern "C" fn(i32, *mut SigInfo, *mut UContext),
        mask: SigSet,
        flags: u32,
    ) -> Self {
        Self { handler: handler as usize, mask, flags: flags | SA_SIGINFO }
    }

    pub fn is_default(self) -> bool {
        self.handler == SIG_DFL as usize
    }

    pub fn is_ignored(self) -> bool {
        self.handler == SIG_IGN as usize
    }
}

extern "C" fn return_from_handler() -> ! {
    invoke(SIGRETURN, 0, [0; 4]);
    crate::exit(127)
}

fn trap(operation: u32, selector: u32, words: [u32; 4]) -> Result<[u32; 4], u32> {
    let reply = invoke(operation, selector, words);
    if reply.status == 0 { Ok(reply.words) } else { Err(reply.words[0]) }
}

pub fn sigaction(signal: i32, action: Option<SigAction>) -> Result<SigAction, u32> {
    #[cfg(target_arch="aarch64")]
    if action.is_some_and(|a| !a.is_default() && !a.is_ignored()) { return Err(crate::ENOSYS); }
    let words = match action {
        None => [SIG_QUERY, 0, 0, 0],
        Some(action) if action.handler == SIG_QUERY as usize => return Err(EINVAL),
        Some(action) => [
            action.handler as u32, action.mask, action.flags, return_from_handler as *const () as u32,
        ],
    };
    let [handler, mask, flags, _] = trap(SIGACTION, signal as u32, words)?;
    Ok(SigAction { handler: handler as usize, mask, flags })
}

pub fn sigprocmask(how: u32, set: Option<SigSet>) -> Result<SigSet, u32> {
    trap(SIGMASK, how, [set.unwrap_or(0), u32::from(set.is_some()), 0, 0]).map(|words| words[0])
}

/// Return the previous alternate stack, optionally installing a new one.
///
/// # Safety
/// An enabled stack must be reserved for signal handling, writable and kept
/// alive until disabled or replaced. The runtime may write to it at any time.
#[cfg(target_arch = "dcpu32")]
pub unsafe fn sigaltstack(stack: Option<SignalStack>) -> Result<SignalStack, u32> {
    let (mode, words) = match stack {
        None => (0, [0; 4]),
        Some(stack) => (1, [stack.ss_sp as u32, stack.ss_size as u32, stack.ss_flags as u32, 0]),
    };
    let [base, size, flags, _] = trap(dcpu32_os_abi::signal::SIGALTSTACK, mode, words)?;
    Ok(SignalStack { ss_sp: base as *mut _, ss_size: size as usize, ss_flags: flags as i32 })
}

pub fn sigpending() -> Result<SigSet, u32> {
    trap(SIGPENDING, 0, [0; 4]).map(|words| words[0])
}

/// Replace the mask while waiting. A caught signal returns EINTR after its handler.
#[cfg(target_arch = "dcpu32")]
pub fn sigsuspend(set: SigSet) -> Result<(), u32> {
    crate::pthread::cancellation::checkpoint(trap(SIGSUSPEND, 1, [set, 0, 0, 0])).map(|_| ())
}

/// Wait for a signal using the current mask.
#[cfg(target_arch = "dcpu32")]
pub fn pause() -> Result<(), u32> {
    crate::pthread::cancellation::checkpoint(trap(SIGSUSPEND, 0, [0; 4])).map(|_| ())
}

/// Wait for and accept a blocked signal from the set without running its handler.
#[cfg(target_arch = "dcpu32")]
pub fn sigwait(set: SigSet) -> Result<i32, u32> {
    loop {
        match trap(SIGWAIT, set, [0; 4]) {
            Err(EINTR) => continue,
            result => return crate::pthread::cancellation::checkpoint(result).map(|words| words[0] as i32),
        }
    }
}

/// Accept a blocked signal and return its cause and sender information.
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn sigwaitinfo(set: SigSet) -> Result<SigInfo, u32> {
    wait_info(set, 0, 0)
}

/// Accept a blocked signal with a relative monotonic timeout.
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn sigtimedwait(set: SigSet, timeout: crate::time::Timespec) -> Result<SigInfo, u32> {
    match crate::time::to_micros(timeout, true) {
        Ok(duration) => wait_info(set, duration, 1),
        // The kernel checks for already-pending signals before using the timeout.
        Err(EINVAL) => wait_info(set, 0, 2),
        Err(_) => wait_info(set, u64::MAX, 1),
    }
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
fn wait_info(set: SigSet, duration: u64, mode: u32) -> Result<SigInfo, u32> {
    let reply = invoke(dcpu32_os_abi::signal::SIGWAIT_INFO, set,
        [duration as u32, (duration >> 32) as u32, mode, 0]);
    let [number, code, pid, uid] = reply.words;
    if reply.status != 0 {
        #[cfg(target_arch = "aarch64")]
        return Err(number);
        #[cfg(target_arch = "dcpu32")]
        return crate::pthread::cancellation::checkpoint(Err(number));
    }
    let code = code as i32;
    let detail = reply.endpoint as i32;
    let has_value = matches!(code, SI_QUEUE | SI_TIMER | SI_MESGQ | SI_ASYNCIO);
    Ok(SigInfo {
        si_signo: number as i32,
        si_code: code,
        si_pid: pid as i32,
        si_uid: uid,
        si_status: if has_value { 0 } else { detail },
        si_value: SigValue { sival_int: if has_value { detail } else { 0 } },
        ..SigInfo::EMPTY
    })
}

/// Queue a signal to one process with the raw 32-bit value.
/// Signal zero checks permissions without adding an event.
#[cfg(target_arch = "dcpu32")]
pub fn sigqueue(pid: i32, signal: i32, value: u32) -> Result<(), u32> {
    trap(dcpu32_os_abi::signal::SIGQUEUE, pid as u32, [signal as u32, value, 0, 0]).map(|_| ())
}

/// Signal a process or process group. Signal zero checks access.
pub fn kill(pid: i32, signal: i32) -> Result<(), u32> {
    trap(KILL, pid as u32, [signal as u32, 0, 0, 0]).map(|_| ())
}

/// Signal the other processes in the caller's process group.
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn kill_group_others(signal: i32) -> Result<(), u32> {
    trap(dcpu32_os_abi::signal::KILL_GROUP_OTHERS, 0, [signal as u32, 0, 0, 0]).map(|_| ())
}

/// Signal one live thread in this process. Signal zero only checks the ID.
#[cfg(target_arch = "dcpu32")]
pub fn pthread_kill(thread: u32, signal: i32) -> Result<(), u32> {
    match trap(dcpu32_os_abi::signal::THREAD_KILL, thread, [signal as u32, 0, 0, 0]) {
        Err(0) => Err(crate::ENOSYS),
        result => result.map(|_| ()),
    }
}

/// Signal a process group. Values below 2 are outside the POSIX domain.
pub fn killpg(group: i32, signal: i32) -> Result<(), u32> {
    if group <= 1 {
        return Err(EINVAL);
    }
    kill(-group, signal)
}

pub fn raise(signal: i32) -> Result<(), u32> {
    trap(SIGRAISE, signal as u32, [0; 4]).map(|_| ())
}

pub const fn sigfillset() -> SigSet {
    SIGNAL_MASK
}
