//! Signal numbers, modes and trap ABI shared by the kernel and user runtime.
pub const SIGACTION: u32 = 19;
pub const SIGMASK: u32 = 20;
pub const SIGPENDING: u32 = 21;
/// A is a task ID in the caller's process, B is the signal (zero probes liveness).
pub const THREAD_KILL: u32 = 96;
pub const SIGRAISE: u32 = 22;
pub const SIGRETURN: u32 = 23;
pub const REPLY_SIGNAL: u32 = 24;
pub const KILL: u32 = 26;
/// Signal the other processes in the caller's process group. B is the signal.
pub const KILL_GROUP_OTHERS: u32 = 106;
pub const REPLY_UIDS: u32 = 27;
/// The POSIX server has dropped a deferred operation without transferring bytes.
pub const CANCEL_DEFERRED: u32 = 28;
/// A is zero to wait with the current mask or one to install the mask in B.
pub const SIGSUSPEND: u32 = 37;
/// Accept one pending blocked signal from the set in A and return its number in B.
pub const SIGWAIT: u32 = 38;
/// A selects query (0) or update (1). B/C/X are base, size and flags in both directions.
pub const SIGALTSTACK: u32 = 48;
/// A=set, B/C=relative microseconds, X=0 indefinite, 1 timed or 2 invalid duration.
/// Reply B/C/X/Y carry signal, code, PID and real UID, A the child status or sigval.
pub const SIGWAIT_INFO: u32 = 49;
/// A=target PID, B=signal number, C=the raw ILP32 union sigval word.
pub const SIGQUEUE: u32 = 50;
/// POSIX service only. A is recipient PID. B=0 reserves a queued signal,
/// B=u32::MAX releases one, otherwise B/C/X/Y give signal, value, sender PID and UID.
pub const SERVICE_SIGNAL: u32 = 90;
/// Own process only. A=0 reserves a slot, A=u32::MAX releases it,
/// otherwise A is the signal and B the value to deliver with SI_ASYNCIO.
pub const AIO_SIGNAL: u32 = 104;
/// Returns the current signal-handler depth in B and mask in C.
pub const JUMP_STATE: u32 = 57;
/// A points to the read-only jump buffer. B is the setjmp return value.
pub const JUMP_RESTORE: u32 = 58;
pub const JUMP_WORDS: usize = 11;
/// Kernel event at endpoint zero, with the PID in B and this selector in C.
pub const EVENT_INTERRUPT: u32 = 1;
/// Private retry result for effect-free IPC, never a POSIX errno.
pub const RESTART_DEFERRED: u32 = 512;

pub const SIGHUP: i32 = 1;
pub const SIGINT: i32 = 2;
pub const SIGQUIT: i32 = 3;
pub const SIGILL: i32 = 4;
pub const SIGTRAP: i32 = 5;
pub const SIGABRT: i32 = 6;
pub const SIGBUS: i32 = 7;
pub const SIGFPE: i32 = 8;
pub const SIGKILL: i32 = 9;
pub const SIGUSR1: i32 = 10;
pub const SIGSEGV: i32 = 11;
pub const SIGUSR2: i32 = 12;
pub const SIGPIPE: i32 = 13;
pub const SIGALRM: i32 = 14;
pub const SIGTERM: i32 = 15;
pub const SIGSTOP: i32 = 16;
pub const SIGCONT: i32 = 17;
pub const SIGCHLD: i32 = 18;
pub const SIGTSTP: i32 = 19;
pub const SIGTTIN: i32 = 20;
pub const SIGTTOU: i32 = 21;
pub const SIGXCPU: i32 = 22;
pub const SIGXFSZ: i32 = 23;
pub const SIGWINCH: i32 = 24;
pub const SIGRTMIN: i32 = 25;
pub const SIGRTMAX: i32 = 32;
/// Synchronous seccomp signal, outside the asynchronous delivery mask.
pub const SIGSYS: i32 = 33;
pub const SIGQUEUE_MAX: usize = 32;

pub const CLD_EXITED: u32 = 1;
pub const CLD_KILLED: u32 = 2;
pub const CLD_DUMPED: u32 = 3;
pub const CLD_TRAPPED: u32 = 4;
pub const CLD_STOPPED: u32 = 5;
pub const CLD_CONTINUED: u32 = 6;

pub const SI_USER: i32 = 0;
pub const SI_QUEUE: i32 = -1;
pub const SI_TIMER: i32 = -2;
pub const SI_MESGQ: i32 = -3;
pub const SI_ASYNCIO: i32 = -4;
pub const SYS_SECCOMP: i32 = 1;
pub const SI_KERNEL: i32 = 128;
pub const ILL_ILLOPC: i32 = 1;
pub const ILL_PRVOPC: i32 = 5;
pub const BUS_ADRALN: i32 = 1;
pub const BUS_ADRERR: i32 = 2;
pub const SEGV_MAPERR: i32 = 1;
pub const SEGV_ACCERR: i32 = 2;
pub const SIG_DFL: u32 = 0;
pub const SIG_IGN: u32 = 1;
pub const SIG_QUERY: u32 = u32::MAX;
pub const SIG_BLOCK: u32 = 0;
pub const SIG_UNBLOCK: u32 = 1;
pub const SIG_SETMASK: u32 = 2;
pub const SA_NODEFER: u32 = 1;
pub const SA_RESETHAND: u32 = 2;
pub const SA_RESTART: u32 = 4;
pub const SA_NOCLDSTOP: u32 = 8;
pub const SA_NOCLDWAIT: u32 = 16;
pub const SA_SIGINFO: u32 = 32;
pub const SA_ONSTACK: u32 = 64;
pub const SS_ONSTACK: i32 = 1;
pub const SS_DISABLE: i32 = 2;
pub const MINSIGSTKSZ: u32 = 2048;
pub const SIGSTKSZ: u32 = 8192;

pub const SIGINFO_BYTES: u32 = 32;
pub const UCONTEXT_BYTES: u32 = 88;

pub const SIGNALS: usize = SIGRTMAX as usize;
pub const SIGNAL_MASK: u32 = ((1 << SIGWINCH) - 1) | (u32::MAX << (SIGRTMIN - 1));
pub const BLOCKABLE_SIGNALS: u32 = SIGNAL_MASK & !((1 << (SIGKILL - 1)) | (1 << (SIGSTOP - 1)));

pub const fn signal_bit(signal: i32) -> Option<u32> {
    if signal >= SIGHUP && signal <= SIGRTMAX {
        let bit = 1 << (signal - 1);
        if SIGNAL_MASK & bit != 0 { return Some(bit); }
    }
    None
}

pub const SIGNAL_FD_PENDING:u32=240;
