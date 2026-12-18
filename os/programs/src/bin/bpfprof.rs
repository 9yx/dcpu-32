#![no_std]
#![no_main]
extern crate alloc;

#[cfg(not(target_arch = "aarch64"))]
#[path = "common/elf32.rs"]
#[allow(dead_code)]
mod elf32;
#[cfg(not(target_arch = "aarch64"))]
#[path = "common/object_file.rs"]
#[allow(dead_code)]
mod object_file;
#[cfg(not(target_arch = "aarch64"))]
#[path = "bpfprof/unwind.rs"]
mod unwind;
#[cfg(not(target_arch = "aarch64"))]
#[path = "bpfprof/cpu.rs"]
mod cpu;
#[cfg(not(target_arch = "aarch64"))]
#[path = "bpfprof/bytecode.rs"]
mod bytecode;
#[cfg(not(target_arch = "aarch64"))]
#[path = "bpfprof/timing.rs"]
mod timing;
#[path = "bpfprof/options.rs"]
mod options;

#[cfg(target_arch = "aarch64")]
use dcpu32_user::request_profile;
#[cfg(target_arch = "aarch64")]
dcpu32_programs::entry!(run; allocator);
#[cfg(not(target_arch = "aarch64"))]
use dcpu32_user::{allocator::Allocator, ffi};
use alloc::{format, vec::Vec};
use dcpu32_programs::{io::{diagnostic, write_all}, startup::Startup};
use dcpu32_user::signal::{
    sigaction, signal_bit, sigprocmask, SigAction, SIGCHLD, SIGINT, SIGQUIT, SIG_BLOCK, SIG_SETMASK,
};
use dcpu32_user::time::{getrusage, monotonic_micros, RUSAGE_CHILDREN};
use dcpu32_user::{execvp_iter, exit, fork, request_name, waitpid, EINTR, ENOENT, ENOTDIR};

#[cfg(not(target_arch = "aarch64"))]
dcpu32_programs::entry!(run);

#[cfg(not(target_arch = "aarch64"))]
#[global_allocator]
static ALLOCATOR: Allocator = Allocator;

#[cfg(not(target_arch = "aarch64"))]
fn bpf(command: i32, attr: &mut [u32]) -> Result<i32, u32> {
    let result = unsafe { ffi::syscall(280, command, attr.as_mut_ptr(), attr.len() as u32 * 4) };
    if result < 0 { Err(unsafe { *ffi::__dcpu_errno_location() } as u32) } else { Ok(result) }
}

// Each request increments its operation's 64-bit counter. The broker executes
// the whole program before it accepts the next request, including first insert.
fn load(kind: u32) -> Result<(i32, i32), u32> {
    #[cfg(not(target_arch = "aarch64"))]
    let profile = kind == dcpu32_user::cpu_profile::PROFILE_EVENT;
    #[cfg(not(target_arch = "aarch64"))]
    let (key_bytes, value_bytes) = if profile { (8, 40) } else { (4, 8) };
    #[cfg(not(target_arch = "aarch64"))]
    let map = bpf(0, &mut [1, key_bytes, value_bytes, 65536])?;
    #[cfg(target_arch = "aarch64")]
    let map = request_profile::create_map()?;
    let insns: [(u8, u8, i16, i32); 22] = [
        (0x61, 0x13, 8, 0),        // r3 = ctx->operation
        (0x63, 0x3a, -4, 0),       // key
        (0x7a, 10, -16, 1),        // initial count
        (0x18, 0x16, 0, map), (0, 0, 0, 0),
        (0xbf, 0xa7, 0, 0), (0x07, 7, 0, -4),
        (0xbf, 0x61, 0, 0), (0xbf, 0x72, 0, 0), (0x85, 0, 0, 1),
        (0x15, 0, 4, 0),           // missing key -> insert
        (0xb7, 1, 0, 1), (0xdb, 0x10, 0, 0), (0xb7, 0, 0, 0), (0x95, 0, 0, 0),
        (0xbf, 0x61, 0, 0), (0xbf, 0x72, 0, 0),
        (0xbf, 0xa3, 0, 0), (0x07, 3, 0, -16), (0xb7, 4, 0, 0),
        (0x85, 0, 0, 2), (0x95, 0, 0, 0),
    ];
    #[cfg(not(target_arch = "aarch64"))]
    let histogram;
    #[cfg(not(target_arch = "aarch64"))]
    let insns = if profile {
        histogram = bytecode::profile_histogram(map);
        &histogram[..]
    } else { &insns[..] };
    let mut code = alloc::vec![0; insns.len() * 8];
    for (out, &(op, regs, offset, imm)) in code.chunks_exact_mut(8).zip(insns.iter()) {
        out[0] = op;
        out[1] = regs;
        out[2..4].copy_from_slice(&offset.to_le_bytes());
        out[4..8].copy_from_slice(&imm.to_le_bytes());
    }
    #[cfg(target_arch = "aarch64")]
    return Ok((map, request_profile::load(kind, &code)?));
    #[cfg(not(target_arch = "aarch64"))]
    {
        let mut attr = [0; 6];
        attr[0] = kind;
        attr[1] = (code.len() / 8) as u32;
        attr[2] = code.as_ptr() as u32;
        attr[4] = c"GPL".as_ptr() as u32;
        Ok((map, bpf(5, &mut attr)?))
    }
}

#[cfg(not(target_arch = "aarch64"))]
fn map_rows<const K: usize, const V: usize>(map: i32) -> Result<Vec<([u32; K], [u64; V])>, u32> {
    let mut key: [u32; K];
    let mut next = [0; K];
    let mut value = [0; V];
    let mut rows = Vec::new();
    let mut attr = [map as u32, 0, 0, 0, 0, 0];
    loop {
        attr[4] = core::ptr::addr_of_mut!(next) as u32;
        match bpf(4, &mut attr) {
            Err(ENOENT) => break,
            Err(error) => return Err(error),
            Ok(_) => {}
        }
        key = next;
        attr[2] = core::ptr::addr_of!(key) as u32;
        attr[4] = core::ptr::addr_of_mut!(value) as u32;
        bpf(1, &mut attr)?;
        rows.push((key, value));
    }
    Ok(rows)
}

fn counts(map: i32) -> Result<Vec<(u64, u32)>, u32> {
    #[cfg(not(target_arch = "aarch64"))]
    let mut rows: Vec<_> = map_rows::<1, 1>(map)?.into_iter().map(|([key], [count])| (count, key)).collect();
    #[cfg(target_arch = "aarch64")]
    let mut rows = {
        let mut rows = Vec::new();
        let mut previous = None;
        while let Some(row) = request_profile::next(map, previous)? {
            previous = Some(row.1);
            rows.push(row);
        }
        rows
    };
    rows.sort_unstable_by_key(|&(count, op)| (core::cmp::Reverse(count), op));
    Ok(rows)
}

fn report(map: i32, child: u32) -> Result<(), u32> {
    let rows = counts(map)?;
    write_all(2, format!("bpfprof: PID {child}, guest POSIX requests\nCOUNT OPERATION\n").as_bytes())?;
    for (count, op) in rows {
        let name = request_name(op).unwrap_or("REQUEST");
        write_all(2, format!("{count} {name} ({op})\n").as_bytes())?;
    }
    Ok(())
}

fn run(start: &Startup<'_>) -> i32 {
    #[cfg(not(target_arch = "aarch64"))]
    const USAGE: &[u8] = b"usage: bpfprof command [args...]\n       bpfprof --cpu [--follow] [--timing] [--symbols elf] [--stack-bytes n] [--interval ms] [--duration ms] {-p pid | command [args...]}\n       bpfprof -p pid [options]\n";
    #[cfg(target_arch = "aarch64")]
    const USAGE: &[u8] = b"usage: bpfprof [--] command [args...]\n";
    let mut args = start.operands().peekable();
    if args.peek().is_some_and(|&arg| arg == b"--help" || arg == b"-h") {
        return write_all(1, USAGE).map_or(1, |()| 0);
    }
    let Some((options, target_spec)) = options::Options::parse(&mut args) else {
        let _ = write_all(2, USAGE);
        return 2;
    };
    #[cfg(target_arch = "aarch64")]
    let command = match target_spec {
        options::Target::Command(command) if !options.cpu => command,
        _ => {
            diagnostic(b"bpfprof", b"", b"CPU sampling unavailable on ARM64");
            return 2;
        }
    };
    #[cfg(not(target_arch = "aarch64"))]
    let (command, kind, cpu, flags, executable, images, mut stream) = {
        let cpu = options.cpu;
        let flags = u32::from(options.follow) * dcpu32_user::cpu_profile::FOLLOW
            | u32::from(options.timing) * dcpu32_user::cpu_profile::TIMING;
        let command = match target_spec {
            options::Target::Process(pid) => {
                let result = (|| {
                    let (map, program) = load(dcpu32_user::cpu_profile::PROFILE_EVENT)?;
                    let signals = signal_bit(SIGINT).unwrap() | signal_bit(SIGQUIT).unwrap();
                    sigprocmask(SIG_BLOCK, Some(signals))?;
                    let images = cpu::Images::prepare(None, &options.symbols)?;
                    let mut stream = dcpu32_user::cpu_profile::SampleStream::new()?;
                    dcpu32_user::cpu_profile::attach(pid, flags, options.stack_words)?;
                    cpu::collect(&mut stream, program, map, pid, images, &options, signals)
                })();
                return result.map_or_else(|error| fail("profile PID", error), |()| 0);
            }
            options::Target::Command(command) => command,
        };
        // Pin a named ELF when possible. PATH lookups and executable scripts use
        // the same search/interpreter semantics as the request profiler; sampled
        // executable fingerprints validate all subsequent symbol lookups.
        let target = if cpu && command.contains(&b'/') {
            dcpu32_user::open(command, dcpu32_user::O_RDONLY | dcpu32_user::O_NONBLOCK | dcpu32_user::O_CLOEXEC)
                .ok().and_then(|fd| match object_file::read_fd(fd) {
                    Ok((data, _)) if data.starts_with(b"\x7fELF") => Some((fd, data)),
                    _ => { let _ = dcpu32_user::close(fd); None }
                })
        } else { None };
        let (executable, data) = target.unzip();
        let images = match cpu::Images::prepare(data, &options.symbols) {
            Ok(images) => images, Err(error) => return fail("load symbols", error),
        };
        let kind = if cpu { dcpu32_user::cpu_profile::PROFILE_EVENT } else { 5 };
        let stream = if cpu {
            match dcpu32_user::cpu_profile::SampleStream::new() {
                Ok(stream) => Some(stream),
                Err(error) => return fail("allocate profile ring", error),
            }
        } else { None };
        (command, kind, cpu, flags, executable, images, stream)
    };
    #[cfg(target_arch = "aarch64")]
    let kind = request_profile::REQUESTS;
    let (map, prog) = match load(kind) {
        Ok(pair) => pair,
        Err(error) => return fail("load eBPF", error),
    };
    let previous_child = match sigaction(SIGCHLD, Some(SigAction::DEFAULT)) {
        Ok(previous) => previous, Err(error) => return fail("prepare wait", error),
    };
    let signals = signal_bit(SIGINT).unwrap() | signal_bit(SIGQUIT).unwrap();
    let mask = match sigprocmask(SIG_BLOCK, Some(signals)) {
        Ok(previous) => previous, Err(error) => return fail("block monitor signals", error),
    };
    let before = match getrusage(RUSAGE_CHILDREN) {
        Ok(usage) => usage, Err(error) => return fail("read child usage", error),
    };
    let wall_start = match monotonic_micros() {
        Ok(start) => start, Err(e) => return fail("read monotonic clock", e),
    };
    #[cfg(not(target_arch = "aarch64"))]
    let ready = if cpu {
        match dcpu32_user::pipe() {
            Ok(ends) => Some(ends), Err(error) => return fail("create startup pipe", error),
        }
    } else { None };
    let child = match fork() {
        Ok(0) => {
            #[cfg(not(target_arch = "aarch64"))]
            if let Some((read, _)) = ready { let _ = dcpu32_user::close(read); }
            if let Err(error) = sigaction(SIGCHLD, Some(previous_child)) {
                exit(fail("restore child signal", error));
            }
            if let Err(error) = sigprocmask(SIG_SETMASK, Some(mask)) {
                exit(fail("restore command signal mask", error));
            }
            #[cfg(not(target_arch = "aarch64"))]
            let attach = if cpu {
                dcpu32_user::cpu_profile::arm_with_flags(flags, options.stack_words)
            } else {
                bpf(0x44500001, &mut [prog as u32]).map(|_| ())
            };
            #[cfg(target_arch = "aarch64")]
            let attach = request_profile::attach(prog);
            if let Err(error) = attach {
                exit(fail("attach eBPF", error));
            }
            #[cfg(not(target_arch = "aarch64"))]
            if let Some((_, write)) = ready {
                if let Err(error) = write_all(write, &[1]) { exit(fail("signal monitor", error)); }
                let _ = dcpu32_user::close(write);
            }
            let path = start.environment().find_map(|s| s.strip_prefix(b"PATH="));
            let argv = core::iter::once(command).chain(args);
            #[cfg(not(target_arch = "aarch64"))]
            let exec = if let Some(fd) = executable {
                let argv: Vec<_> = argv.collect();
                let env: Vec<_> = start.environment().collect();
                dcpu32_user::fexecve(fd, &argv, &env)
            } else {
                execvp_iter(command, path, argv, start.environment())
            };
            #[cfg(target_arch = "aarch64")]
            let exec = execvp_iter(command, path, argv, start.environment());
            let err = match exec {
                Ok(never) => match never {}, Err(error) => error,
            };
            diagnostic(b"bpfprof", command, b"cannot execute");
            exit(if matches!(err, ENOENT | ENOTDIR) { 127 } else { 126 });
        }
        Ok(pid) => pid,
        Err(error) => return fail("fork", error),
    };
    #[cfg(not(target_arch = "aarch64"))]
    let collection = if let Some((read, write)) = ready {
        let _ = dcpu32_user::close(write);
        let mut byte = [0];
        let signal = loop {
            match dcpu32_user::read(read, &mut byte) {
                Err(EINTR) => continue,
                result => break result,
            }
        };
        let _ = dcpu32_user::close(read);
        match signal {
            Ok(1) => cpu::collect(stream.as_mut().unwrap(), prog, map, child as u32, images, &options, signals),
            Ok(_) => Ok(()), // The child reports its own setup failure.
            Err(error) => Err(error),
        }
    } else { Ok(()) };
    let status = loop {
        match waitpid(child, 0) {
            Ok((_, status)) => break status,
            Err(EINTR) => continue,
            Err(error) => return fail("waitpid", error),
        }
    };
    let timing = monotonic_micros().and_then(|now| {
        let usage = getrusage(RUSAGE_CHILDREN)?;
        let micros = |t: dcpu32_user::select::Timeval| t.tv_sec * 1_000_000 + i64::from(t.tv_usec);
        write_all(2, format!("elapsed_us {}  user_us {}  system_us {}\n",
            now.saturating_sub(wall_start), micros(usage.ru_utime) - micros(before.ru_utime),
            micros(usage.ru_stime) - micros(before.ru_stime)).as_bytes())
    });
    if let Err(error) = timing { return fail("read command timing", error); }
    #[cfg(not(target_arch = "aarch64"))]
    let result = if cpu { collection } else { report(map, child as u32) };
    #[cfg(target_arch = "aarch64")]
    let result = report(map, child as u32);
    if let Err(error) = result { return fail("read profile", error); }
    let signal = status & 0x7f;
    if signal != 0 { 128 + signal } else { (status >> 8) & 0xff }
}

fn fail(action: &str, error: u32) -> i32 {
    diagnostic(b"bpfprof", action.as_bytes(), format!("errno {error}").as_bytes());
    1
}
