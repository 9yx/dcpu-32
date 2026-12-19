#![no_std]
#![no_main]
use dcpu32_programs::{io::write_all, startup::Startup};
use dcpu32_user as os;
dcpu32_programs::entry!(run; allocator);

static mut MARK: u32 = 41;
fn run(start: &Startup<'_>) -> i32 {
    let mode = start.operands().next();
    if mode == Some(b"faults") {
        return faults().err().unwrap_or(0) as i32;
    }
    if let Some(mode @ (b"denials" | b"queries" | b"clocks")) = mode {
        return local_calls(mode).err().unwrap_or(0) as i32;
    }
    if mode == Some(b"preempt") {
        return preempt().err().unwrap_or(0) as i32;
    }
    if mode == Some(b"cputimer") {
        return cpu_timer().err().unwrap_or(0) as i32;
    }
    if mode == Some(b"timer") {
        return timer().err().unwrap_or(0) as i32;
    }
    if mode == Some(b"orphan") {
        // Leave an exited child for the console to adopt and reap.
        return match os::fork() {
            Ok(0) => os::exit(0),
            Ok(_) => 0,
            Err(error) => error as i32,
        };
    }
    if let Some(mode @ (b"slots" | b"ready" | b"workers" | b"queues" | b"calls" | b"refill")) = mode {
        return capacity(mode).err().unwrap_or(0) as i32;
    }
    if mode == Some(b"duo") {
        return remote_calls().err().unwrap_or(0) as i32;
    }
    if mode == Some(b"ipc") {
        return ipc_objects().err().unwrap_or(0) as i32;
    }
    if mode == Some(b"resize") {
        let test = || -> Result<(), u32> {
            let path = b"/data/resizeprobe";
            let fd = os::open_mode(path, os::O_WRONLY | os::O_CREAT | os::O_EXCL, 0o600)?;
            let result = (|| {
                write_all(fd, b"test")?;
                os::ftruncate(fd, 0)?;
                if os::fstat(fd)?.st_size != 0 {
                    return Err(os::EIO);
                }
                Ok(())
            })();
            let closed = os::close(fd);
            os::unlink(path)?;
            result.and(closed)
        };
        return test().err().unwrap_or(0) as i32;
    }
    match exercise() {
        Ok(()) => {
            let _ = write_all(1, b"fork exec waitpid OK\n");
            0
        }
        Err(e) => e as i32,
    }
}
// These probes use only explicit FP instructions in the soft-float image.
fn set_fp_marker(value: u64) {
    unsafe {
        core::arch::asm!(".arch_extension fp", "fmov d31, {0}", "msr fpsr, {0}", in(reg) value);
    }
}

fn fp_marker_is(value: u64) -> bool {
    let (lane, status): (u64, u64);
    unsafe {
        core::arch::asm!(".arch_extension fp", "fmov {0}, d31", "mrs {1}, fpsr", out(reg) lane, out(reg) status);
    }
    (lane, status) == (value, value)
}

fn exercise() -> Result<(), u32> {
    let me = os::getpid()?;
    let mut tasks = [os::process::ProcessStatus::EMPTY; os::process::MAX_TASKS];
    let count = os::process::snapshot_long(&mut tasks)?;
    if !tasks[..count]
        .iter()
        .any(|t| t.pid == me && t.parent == 1 && t.virtual_kib.unwrap_or_default() > 0)
    {
        return Err(94);
    }
    let mut args = [0; os::process::ARGUMENT_BYTES];
    let n = os::process::arguments(me, &mut args)?;
    if !args[..n].starts_with(b"proctest\0") {
        return Err(95);
    }

    let fd = os::open_mode(
        b"/tmp/process",
        os::O_RDWR | os::O_CREAT | os::O_EXCL,
        0o600,
    )?;
    os::unlink(b"/tmp/process")?;
    write_all(fd, b"ab")?;
    os::lseek(fd, 0, 0)?;
    let mut byte = [0];
    set_fp_marker(17);
    let child = os::fork()?;
    if child == 0 {
        if !fp_marker_is(17) { os::exit(97); }
        set_fp_marker(2);
        unsafe {
            core::ptr::write_volatile(&raw mut MARK, 42);
        }
        let ok = os::getpid() != Ok(me)
            && os::read(fd, &mut byte) == Ok(1)
            && byte == *b"a"
            && os::close(fd).is_ok();
        os::exit(if ok { 37 } else { 1 });
    }
    let status = match os::waitpid(child, os::WNOHANG)? {
        (0, 0) => os::waitpid(child, 0)?,
        done => done,
    };
    if !fp_marker_is(17) || status != (child, 37 << 8)
        || os::waitpid(child, 0) != Err(os::ECHILD)
        || unsafe { core::ptr::read_volatile(&raw const MARK) } != 41
        || byte != [0]
        || os::read(fd, &mut byte)? != 1
        || byte != *b"b"
    {
        return Err(90);
    }
    let crashed = os::fork()?;
    if crashed == 0 {
        unsafe {
            core::arch::asm!("brk #0", options(noreturn));
        }
    }
    if os::waitpid(crashed, 0)? != (crashed, os::signal::SIGILL) {
        return Err(93);
    }
    let (reader, writer) = os::pipe()?;
    let child = os::fork()?;
    if child == 0 {
        let ok = os::close(reader).is_ok()
            && os::poll::poll(&mut [], 10) == Ok(0)
            && write_all(writer, b"p").is_ok();
        os::exit(if ok { 0 } else { 1 });
    }
    os::close(writer)?;
    let mut watch = [os::poll::PollFd::new(reader, os::poll::POLLIN)];
    if os::poll::poll(&mut watch, 1000)? != 1
        || watch[0].revents & os::poll::POLLIN == 0
        || os::read(reader, &mut byte)? != 1
        || byte != *b"p"
        || os::read(reader, &mut byte)? != 0
        || os::waitpid(child, 0)? != (child, 0)
    {
        return Err(92);
    }
    os::close(reader)?;
    let probe = if os::lstat(b"/tmp/execprobe").is_ok() {
        b"/tmp/execprobe".as_slice()
    } else {
        b"/data/bin/execprobe"
    };
    let child = os::fork()?;
    if child == 0 {
        if os::execve(b"/tmp/no-such-command", &[b"x"], &[]) != Err(os::ENOENT)
            || !fp_marker_is(17) {
            os::exit(81);
        }
        if os::dup2(fd, 9).is_err()
            || os::dup2(fd, 10).is_err()
            || os::fcntl(9, os::F_SETFD, os::FD_CLOEXEC).is_err()
        {
            os::exit(82);
        }
        let Err(errno) = os::execve(probe, &[b"alias", b"a b", b""], &[b"K=v"]);
        os::exit(errno as i32);
    }
    if os::waitpid(-1, 0)? != (child, 73 << 8) {
        return Err(91);
    }
    let usage = os::time::getrusage(os::time::RUSAGE_CHILDREN)?;
    if usage.ru_stime.tv_sec == 0 && usage.ru_stime.tv_usec == 0 {
        return Err(96);
    }
    os::close(fd)
}

// Return only newly allocated IDs so the host can exercise ipcrm safely.
fn ipc_objects() -> Result<(), u32> {
    use dcpu32_programs::io::number;
    use os::{sysv_message as queue, sysv_semaphore as sem};
    let q = queue::msgget(queue::IPC_PRIVATE, 0o600)?;
    let s = match sem::semget(sem::IPC_PRIVATE, 1, 0o600) {
        Ok(s) => s,
        Err(e) => {
            let _ = queue::remove(q);
            return Err(e);
        }
    };
    let result = (|| {
        write_all(1, number(q as u64, &mut [0; 20]))?;
        write_all(1, b" ")?;
        write_all(1, number(s as u64, &mut [0; 20]))?;
        write_all(1, b"\n")
    })();
    if result.is_err() {
        let _ = queue::remove(q);
        let _ = sem::remove(s);
    }
    result
}

// No kernel entry between timestamps. CLOCK_MONOTONIC reads the
// architectural counter, so only preemption can interrupt this loop.
fn compute(tag: u32) -> Result<(u64, u64), u32> {
    use os::time::{clock_gettime, CLOCK_MONOTONIC};
    let now = || {
        let t = clock_gettime(CLOCK_MONOTONIC).unwrap();
        t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64
    };
    let local = tag;
    let start = now();
    let end = loop {
        if unsafe { core::ptr::read_volatile(&raw const MARK) != core::ptr::read_volatile(&local) } {
            return Err(os::EIO);
        }
        let current = now();
        if current - start >= 80_000_000 { break current; }
    };
    Ok((start, end))
}

// Both sides of fork issue an unsupported 64-bit alias of CALL. A
// rejection must preserve x0 and return ENOSYS without renewing the slice.
fn clock_reads() -> Result<(), u32> {
    use os::time::*;
    let pid = os::getpid()? as i32;
    let reference = clock_getcpuclockid(pid)?;
    if clock_getcpuclockid(0)? != reference { return Err(os::EIO); }
    let read = |clock| {
        let t = clock_gettime(clock)?;
        Ok::<_, u32>((t.tv_sec, t.tv_nsec))
    };
    let initial = [read(reference)?, read(CLOCK_THREAD_CPUTIME_ID)?];
    let mut last = initial;
    for _ in 0..2 {
        let start = monotonic_micros()?;
        while monotonic_micros()?.wrapping_sub(start) < 20_000 {
            let now = [read(CLOCK_PROCESS_CPUTIME_ID)?, read(CLOCK_THREAD_CPUTIME_ID)?];
            if now[0] < last[0] || now[1] < last[1] { return Err(os::EIO); }
            last = now;
        }
        os::process::sched_yield()?;
    }
    if last[0] <= initial[0] || last[1] <= initial[1] || read(reference)? < last[0]
        || read(CLOCK_THREAD_CPUTIME_ID)? < last[1] { return Err(os::EIO); }
    Ok(())
}

fn local_calls(mode: &[u8]) -> Result<(), u32> {
    let child = os::fork()?;
    if mode == b"clocks" {
        clock_reads()?;
    } else {
        repeated_calls(child, mode == b"queries")?;
    }
    if child == 0 { os::exit(0); }
    if os::waitpid(child, 0)? != (child, 0) { return Err(os::EIO); }
    Ok(())
}

fn repeated_calls(child: i32, queries: bool) -> Result<(), u32> {
    let tag = if child == 0 { 42u64 } else { 43 };
    // Nonzero PID forces the reference queries through the coordinator.
    let expected = if queries {
        if child == 0 { os::setpgid(0, 0)?; }
        let pid = os::getpid()? as i32;
        let group = os::getpgid(pid)?;
        if child == 0 && group != pid { return Err(os::EIO); }
        Some((group, os::getsid(pid)?))
    } else { None };
    let start = os::time::monotonic_micros()?;
    loop {
        if let Some(ids) = expected {
            if (os::getpgid(0)?, os::getsid(0)?) != ids { return Err(os::EIO); }
        } else {
            let (actual, status, errno): (u64, u64, u64);
            unsafe {
                core::arch::asm!("svc #0",
                    inout("x8") 0x1_0000_0001u64 => status,
                    inout("x0") tag => actual,
                    inout("x1") 0u64 => errno,
                );
            }
            if (actual, status, errno) != (tag, u64::from(u32::MAX), 38) { return Err(os::EIO); }
        }
        if os::time::monotonic_micros()?.wrapping_sub(start) >= 40_000 { break; }
    }
    Ok(())
}

fn preempt() -> Result<(), u32> {
    let (reader, writer) = os::pipe()?;
    let child = os::fork()?;
    let tag = if child == 0 { 42 } else { 43 };
    unsafe { core::ptr::write_volatile(&raw mut MARK, tag) };
    let (start, end) = compute(tag)?;
    if child == 0 {
        os::close(reader)?;
        write_all(writer, &start.to_le_bytes())?;
        write_all(writer, &end.to_le_bytes())?;
        os::exit(0);
    }
    os::close(writer)?;
    let mut times = [0; 16];
    if os::waitpid(child, 0)? != (child, 0) || os::read(reader, &mut times)? != times.len() {
        return Err(os::EIO);
    }
    os::close(reader)?;
    let other_start = u64::from_le_bytes(times[..8].try_into().unwrap());
    let other_end = u64::from_le_bytes(times[8..].try_into().unwrap());
    if start.max(other_start) >= end.min(other_end) { return Err(os::EAGAIN); }
    Ok(())
}

// Exercise the real lower-EL vectors. Each child must die from the
// expected signal and leave its parent able to fork and reap again.
fn faults() -> Result<(), u32> {
    use core::arch::asm;
    use os::signal::{SIGBUS, SIGILL, SIGSEGV};
    for (case, expected) in [SIGBUS, SIGBUS, SIGILL, SIGSEGV, SIGILL].into_iter().enumerate() {
        let pid = os::fork()?;
        if pid == 0 {
            unsafe {
                match case {
                    0 => asm!("adr x9, .", "add x9, x9, #1", "br x9", out("x9") _),
                    1 => asm!("add x9, sp, #1", "ldxr w10, [x9]", out("x9") _, out("x10") _),
                    2 => asm!("udf #0"),
                    3 => asm!("mov x9, xzr", "ldr x10, [x9]", out("x9") _, out("x10") _),
                    _ => asm!("svc #0x7fff"),
                }
            }
            os::exit(1);
        }
        if os::waitpid(pid, 0)? != (pid, expected) { return Err(100 + case as u32); }
    }
    Ok(())
}

fn cpu_timer() -> Result<(), u32> {
    use os::signal::*;
    use os::time::*;
    let bit = signal_bit(SIGRTMIN).unwrap();
    let old = sigprocmask(SIG_BLOCK, Some(bit))?;
    for clock in [CLOCK_PROCESS_CPUTIME_ID, CLOCK_THREAD_CPUTIME_ID] {
        let start = clock_gettime(clock)?;
        let id = timer_create(clock, Some(TimerNotification::Signal { number: SIGRTMIN, value: 41 }))?;
        let zero = Itimerspec::default();
        let alarm = Itimerspec { it_value: Timespec::new(0, 3_000_000), ..zero };
        if timer_settime(id, 0, alarm)? != zero { return Err(os::EIO); }
        // The architectural counter needs no syscall during the busy slice.
        let until = monotonic_micros()? + 6000;
        while monotonic_micros()? < until { core::hint::spin_loop(); }
        let info = sigtimedwait(bit, Timespec::new(0, 0))?;
        let end = clock_gettime(clock)?;
        let ns = (end.tv_sec - start.tv_sec) * 1_000_000_000 + i64::from(end.tv_nsec - start.tv_nsec);
        if ns < 3_000_000 || info.si_code != SI_TIMER || unsafe { info.si_value.sival_int } != 41
            || timer_getoverrun(id)? != 0 || timer_gettime(id)? != zero { return Err(os::EIO); }
        timer_delete(id)?;
        if timer_gettime(id) != Err(os::EINVAL) { return Err(os::EIO); }
    }
    sigprocmask(SIG_SETMASK, Some(old))?;
    Ok(())
}

fn timer() -> Result<(), u32> {
    use os::signal::*;
    use os::time::{Timespec, nanosleep};
    if kill_group_others(0) != Err(os::EPERM) {
        return Err(os::EIO);
    }
    os::setpgid(0, 0)?;
    let mask = signal_bit(SIGCHLD).unwrap();
    sigprocmask(SIG_BLOCK, Some(mask))?;
    nanosleep(Timespec::new(0, 1_000_000), None)?;
    let child = os::fork()?;
    if child == 0 {
        let _ = nanosleep(Timespec::new(2, 0), None);
        os::exit(1);
    }
    let expired = matches!(sigtimedwait(mask, Timespec::new(0, 10_000_000)), Err(os::EAGAIN));
    kill_group_others(SIGKILL)?;
    let info = sigtimedwait(mask, Timespec::new(1, 0));
    let (_, status) = os::waitpid(child, 0)?;
    if !expired || status != SIGKILL || info?.si_pid != child {
        return Err(os::EIO);
    }
    Ok(())
}

// Two runnable processes fit on remote workers alone. Let each take
// turns making a register call while its sibling holds the other CPU.
fn remote_calls() -> Result<(), u32> {
    let child = os::fork()?;
    let pid = os::getpid()?;
    for round in 0..96 {
        // Let the server finish the other caller's reply before the
        // next request. A single yield can serialize the two clients.
        for _ in 0..5 { os::process::sched_yield()?; }
        if (round % 2 == 0) == (child == 0) {
            let start = os::time::monotonic_micros()?;
            while os::time::monotonic_micros()?.wrapping_sub(start) < 300 { core::hint::spin_loop(); }
        }
        if os::getpid()? != pid || pid == 0 { return Err(os::EIO); }
    }
    if child == 0 { os::exit(42); }
    if os::waitpid(child, 0)? != (child, 42 << 8) { return Err(os::EIO); }
    Ok(())
}

// Stagger register calls among CPU-bound siblings. Each reply must still
// identify the original caller, even if a different peer finished first.
fn call_rounds(tag: u32) -> Result<(), u32> {
    let pid = os::getpid()?;
    for round in 0..12 {
        for _ in 0..4 { os::process::sched_yield()?; }
        if (tag + round) % 3 == 0 {
            let start = os::time::monotonic_micros()?;
            while os::time::monotonic_micros()?.wrapping_sub(start) < 300 { core::hint::spin_loop(); }
        } else if os::getpid()? != pid || pid == 0 { return Err(os::EIO); }
    }
    Ok(())
}

fn compete(mode: &[u8], tag: u32) -> Result<(), u32> {
    if mode == b"calls" { return call_rounds(tag); }
    if mode != b"refill" { return compute(tag).map(|_| ()); }
    // Explicit PID queries end a yield sequence without blocking on the
    // POSIX server. Keep nine contenders runnable and vary the slow lane.
    let pid = os::getpid()? as i32;
    let group = os::getpgid(pid)?;
    for round in 0..96 {
        if (tag + round) % 4 == 0 {
            let start = os::time::monotonic_micros()?;
            while os::time::monotonic_micros()?.wrapping_sub(start) < 120 { core::hint::spin_loop(); }
        }
        os::process::sched_yield()?;
        if os::getpgid(pid)? != group || os::getpgid(0)? != group
            || unsafe { core::ptr::read_volatile(&raw const MARK) } != tag {
            return Err(os::EIO);
        }
    }
    Ok(())
}

// Keep every child live until fork reports exhaustion. The last writer
// belongs to the parent, so closing it releases all readers together.
fn capacity(mode: &[u8]) -> Result<(), u32> {
    let (reader, writer) = os::pipe()?;
    let mut children = [0; 8];
    let mut count = 0;
    let full = loop {
        match os::fork() {
            Ok(0) => {
                let tag = count as u32 + 100;
                unsafe { core::ptr::write_volatile(&raw mut MARK, tag) };
                // Keep earlier children runnable while later siblings fork.
                // A failed yield still closes the writer and reports failure.
                let yielded = mode != b"ready" || (0..8).all(|_| os::process::sched_yield().is_ok());
                let ok = os::close(writer).is_ok() && yielded
                    && os::read(reader, &mut [0]) == Ok(0)
                    && unsafe { core::ptr::read_volatile(&raw const MARK) } == tag;
                // Let peers finish their deferred pipe reads before competing
                // for more runnable slots than there are secondary CPUs.
                if ok && matches!(mode, b"workers" | b"queues" | b"calls" | b"refill") {
                    // Each deferred read needs several server and client
                    // turns. Allow a full queue rotation per sibling.
                    for _ in 0..children.len() * children.len() { os::process::sched_yield()?; }
                    compete(mode, tag)?;
                }
                os::exit(if ok { tag as i32 } else { 1 });
            }
            Ok(pid) if count < children.len() => {
                children[count] = pid;
                count += 1;
            }
            Ok(pid) => break Some(pid),
            Err(os::EAGAIN) => break None,
            Err(e) => return Err(e),
        }
    };
    os::close(reader)?;
    os::close(writer)?;
    if matches!(mode, b"queues" | b"calls" | b"refill") {
        // Keep the parent runnable with eight children, even on eight CPUs.
        for _ in 0..children.len() * children.len() { os::process::sched_yield()?; }
        compete(mode, 41)?;
    }
    if let Some(pid) = full {
        os::waitpid(pid, 0)?;
    }
    let mut ok = full.is_none() && count == children.len();
    for (index, &pid) in children[..count].iter().enumerate().rev() {
        ok &= os::waitpid(pid, 0)? == (pid, (100 + index as i32) << 8);
    }
    if !ok || unsafe { core::ptr::read_volatile(&raw const MARK) } != 41 {
        return Err(os::EIO);
    }
    Ok(())
}
