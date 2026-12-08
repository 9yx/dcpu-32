#![no_std]
#![no_main]

use dcpu32_programs::{io::{diagnostic, number, write_all}, startup::Startup};
use dcpu32_user::{
    execvp_iter, exit, fork,
    ffi::{LC_NUMERIC, locale_name_from_environment, named_numeric_symbols},
    signal::{sigaction, signal_bit, sigprocmask, SigAction, SIG_BLOCK, SIG_SETMASK, SIGCHLD, SIGINT, SIGQUIT},
    time::{clock_gettime, getrusage, CLOCK_MONOTONIC, RUSAGE_CHILDREN},
    waitpid, EINTR, ENOENT, ENOTDIR,
};

dcpu32_programs::entry!(run; allocator);

const MICROS_PER_SECOND: u64 = 1_000_000;

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands();
    let command = loop {
        match args.next() {
            Some(b"-p") => {}
            Some(b"--") => break args.next(),
            Some(option) if option.len() > 1 && option.starts_with(b"-") => {
                diagnostic(b"time", option, b"invalid option");
                return 2;
            }
            value => break value,
        }
    };
    let Some(command) = command else {
        diagnostic(b"time", b"", b"usage: time [-p] utility [argument...]");
        return 2;
    };

    let Ok(previous_child) = sigaction(SIGCHLD, Some(SigAction::DEFAULT)) else {
        return failure(b"cannot prepare child status");
    };
    // The command still sees terminal interrupts. Keep the monitor alive
    // until it can report timing and the command's termination status.
    let signals = signal_bit(SIGINT).unwrap() | signal_bit(SIGQUIT).unwrap();
    let Ok(mask) = sigprocmask(SIG_BLOCK, Some(signals)) else {
        return failure(b"cannot block monitor signals");
    };
    let Ok(before) = measure() else {
        return failure(b"cannot read process times");
    };
    let child = match fork() {
        Ok(0) => {
            if sigaction(SIGCHLD, Some(previous_child)).is_err()
                || sigprocmask(SIG_SETMASK, Some(mask)).is_err()
            {
                exit(failure(b"cannot restore command signals"));
            }
            let path = start.environment().find_map(|entry| entry.strip_prefix(b"PATH="));
            let argv = core::iter::once(command).chain(args);
            let error = match execvp_iter(command, path, argv, start.environment()) {
                Ok(never) => match never {},
                Err(error) => error,
            };
            if matches!(error, ENOENT | ENOTDIR) {
                diagnostic(b"time", command, b"not found");
                exit(127);
            }
            diagnostic(b"time", command, b"cannot execute");
            exit(126);
        }
        Ok(pid) => pid,
        Err(_) => return failure(b"cannot create process"),
    };
    let status = loop {
        match waitpid(child, 0) {
            Ok((_, status)) => break status,
            Err(EINTR) => {}
            Err(_) => return failure(b"cannot wait for process"),
        }
    };
    let signal = status & 0x7f;
    let command_status = if signal == 0 { (status >> 8) & 0xff } else { 128 + signal };
    let Ok(after) = measure() else {
        diagnostic(b"time", b"", b"cannot read process times");
        return command_status;
    };
    let elapsed = core::array::from_fn(|index| after[index].saturating_sub(before[index]));
    let radix = locale_name_from_environment(LC_NUMERIC, |name| start.environment_value(name))
        .and_then(|name| named_numeric_symbols(name).ok())
        .map_or(b".".as_slice(), |(radix, _)| radix);
    if report(elapsed, radix).is_err() {
        diagnostic(b"time", b"", b"cannot write timing");
    }
    command_status
}

fn measure() -> Result<[u64; 3], u32> {
    let now = clock_gettime(CLOCK_MONOTONIC)?;
    let usage = getrusage(RUSAGE_CHILDREN)?;
    let micros = |seconds: i64, fraction: i32| seconds as u64 * MICROS_PER_SECOND + fraction as u64;
    Ok([
        micros(now.tv_sec, now.tv_nsec / 1000),
        micros(usage.ru_utime.tv_sec, usage.ru_utime.tv_usec),
        micros(usage.ru_stime.tv_sec, usage.ru_stime.tv_usec),
    ])
}

fn failure(message: &[u8]) -> i32 {
    diagnostic(b"time", b"", message);
    1
}

fn report(elapsed: [u64; 3], radix: &[u8]) -> Result<(), u32> {
    let mut output = [0; 96 + 12];
    let mut used = 0;
    for (label, micros) in [b"real ".as_slice(), b"user ", b"sys "].into_iter().zip(elapsed) {
        output[used..used + label.len()].copy_from_slice(label);
        used += label.len();
        let mut digits = [0; 20];
        let seconds = number(micros / MICROS_PER_SECOND, &mut digits);
        output[used..used + seconds.len()].copy_from_slice(seconds);
        used += seconds.len();
        output[used..used + radix.len()].copy_from_slice(radix);
        used += radix.len();
        let mut fractional = *b"000000\n";
        let mut micros = micros % MICROS_PER_SECOND;
        for digit in fractional[..6].iter_mut().rev() {
            *digit += (micros % 10) as u8;
            micros /= 10;
        }
        output[used..used + fractional.len()].copy_from_slice(&fractional);
        used += fractional.len();
    }
    write_all(2, &output[..used])
}
