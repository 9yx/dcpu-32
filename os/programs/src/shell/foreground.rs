//! Coordinate foreground ownership with pipeline start in the shell adapter.
use super::{jobs::{Job, Jobs, MAX_JOBS}, syntax::REDIRECT_FDS};
use crate::io::{diagnostic, number, write_all};
use dcpu32_user::signal::{
    kill, raise, sigpending, sigprocmask, signal_bit, signal_name, SigSet, SIGCONT, SIGHUP, SIGINT, SIGSTOP, SIGTSTP, SIGTTIN, SIGTTOU,
    SIG_BLOCK, SIG_SETMASK,
};
use dcpu32_user::{
    close, fcntl, getpgid, getpgrp, pipe2, read, setpgid, tcgetattr, tcgetpgrp, tcsetattr, tcsetpgrp, waitpid,
    EINTR, F_DUPFD_CLOEXEC, O_CLOEXEC, WCONTINUED, WNOHANG, WUNTRACED,
};
use dcpu32_user::process::MAX_TASKS;
use dcpu32_user::termios::{Termios, TCSADRAIN};

pub(super) const WAIT_CHANGES: u32 = WUNTRACED | WCONTINUED;

#[derive(Clone, Copy)]
pub(super) struct Terminal {
    fd: i32,
    shell_group: i32,
}

impl Terminal {
    pub(super) fn owned_by_shell(fd: i32) -> Option<Self> {
        let shell_group = getpgrp().ok()?;
        if tcgetpgrp(fd).ok()? != shell_group {
            return None;
        }
        // Job control keeps its terminal when a command redirects stdin.
        let fd = fcntl(fd, F_DUPFD_CLOEXEC, REDIRECT_FDS as u32).ok()?;
        Some(Self { fd, shell_group })
    }

    pub(super) fn modes(self) -> Result<Termios, u32> {
        tcgetattr(self.fd)
    }

    fn set_modes(self, modes: &Termios) -> Result<(), u32> {
        tcsetattr(self.fd, TCSADRAIN, modes)
    }

    fn give_to(self, group: i32) -> Result<(), u32> {
        tcsetpgrp(self.fd, group)
    }

    fn reclaim(self) -> Result<(), u32> {
        self.give_to(self.shell_group)
    }
}

pub(super) struct Launch {
    terminal: Option<Terminal>,
    grouped: bool,
    reader: i32,
    writer: i32,
    previous_mask: SigSet,
    group: i32,
    handed_off: bool,
}

impl Launch {
    pub(super) fn new(terminal: Option<Terminal>, grouped: bool) -> Result<Self, u32> {
        let launch_signals = signal_bit(SIGINT).unwrap() | signal_bit(SIGTSTP).unwrap();
        let previous_mask = sigprocmask(SIG_BLOCK, Some(launch_signals))?;
        let (reader, writer) = match pipe2(O_CLOEXEC) {
            Ok(pipe) => pipe,
            Err(errno) => {
                let _ = sigprocmask(SIG_SETMASK, Some(previous_mask));
                return Err(errno);
            }
        };
        Ok(Self { terminal, grouped, reader, writer, previous_mask, group: 0, handed_off: false })
    }

    pub(super) fn join(&mut self, pid: i32) -> Result<(), u32> {
        if self.group == 0 {
            self.group = pid;
        }
        if self.grouped {
            setpgid(pid, self.group)?;
        }
        Ok(())
    }

    /// The child keeps terminal signals blocked until it has their default
    /// dispositions and the parent releases the complete pipeline.
    pub(super) fn wait_in_child(&self) -> bool {
        let _ = close(self.writer);
        let mut token = [0];
        let released = loop {
            match read(self.reader, &mut token) {
                Ok(1) => break token == [1],
                Err(EINTR) => continue,
                _ => break false,
            }
        };
        let _ = close(self.reader);
        released && sigprocmask(SIG_SETMASK, Some(self.previous_mask)).is_ok()
    }

    pub(super) fn release(&mut self, stages: usize, foreground: bool) -> Result<(), u32> {
        if let Some(terminal) = self.terminal {
            if foreground {
                terminal.give_to(self.group)?;
                self.handed_off = true;
            }
            // Ctrl+C during grouping may have reached children still in the
            // shell group. Abort the gated pipeline before any side effects.
            let interrupt = signal_bit(SIGINT).unwrap();
            if self.previous_mask & interrupt == 0 && sigpending()? & interrupt != 0 {
                return Err(EINTR);
            }
        }
        // One atomic write releases every child. Keep our reader until then
        // so loss of all children cannot raise SIGPIPE in the shell.
        write_all(self.writer, &[1; MAX_TASKS][..stages])
    }

    pub(super) fn close_gate(&self) {
        // On failure EOF makes already-forked children exit before redirection.
        let _ = close(self.writer);
        let _ = close(self.reader);
        let _ = sigprocmask(SIG_SETMASK, Some(self.previous_mask));
    }

    pub(super) fn group(&self) -> i32 {
        self.group
    }

    pub(super) fn reclaim_terminal(&self) -> Result<(), u32> {
        if self.handed_off {
            self.terminal.unwrap().reclaim()?;
        }
        Ok(())
    }
}

pub(super) fn refresh(jobs: &mut Jobs) {
    if !jobs.has_tracked_children() {
        return;
    }
    loop {
        match waitpid(-1, WAIT_CHANGES | WNOHANG) {
            Ok((pid, status)) if pid != 0 => jobs.record(pid, status),
            Err(EINTR) => continue,
            _ => return,
        }
    }
}

pub(super) fn notify(jobs: &mut Jobs) {
    refresh(jobs);
    report_notices(jobs, true);
}

pub(super) fn report_notices(jobs: &mut Jobs, retire: bool) {
    for id in 1..=MAX_JOBS {
        if let Some(job) = jobs.get(id).filter(|job| job.notice) {
            if report(jobs, job, Listing::Default, 2).is_ok() {
                if retire {
                    jobs.reported(id);
                } else {
                    jobs.notice_delivered(id);
                }
            }
        }
    }
}

pub(super) fn announce(jobs: &mut Jobs, job: Job) {
    let pid = job.last_pid();
    let id = jobs.retain(job);
    let mut digits = [0; 20];
    let _ = write_all(2, b"[")
        .and_then(|()| write_all(2, number(id as u64, &mut digits)))
        .and_then(|()| write_all(2, b"] "))
        .and_then(|()| write_all(2, number(pid as u64, &mut digits)))
        .and_then(|()| write_all(2, b"\n"));
}

fn collect_pipeline(jobs: &mut Jobs, job: &mut Job, notify: bool) -> bool {
    // Wait for any direct child so a stage that has moved to a different
    // process group still contributes to the result. Other jobs can change
    // state while this pipeline has the terminal.
    loop {
        if job.status().is_some() {
            break false;
        }
        let running = job.running();
        let options = WAIT_CHANGES | if running { 0 } else { WNOHANG };
        match waitpid(-1, options) {
            Ok((0, _)) => break false,
            Ok((pid, status)) => {
                if !job.record(pid, status) {
                    jobs.record(pid, status);
                    if notify {
                        report_notices(jobs, true);
                    }
                }
            }
            Err(EINTR) => continue,
            Err(_) => break running,
        }
    }
}

pub(super) fn wait_in_subshell(jobs: &mut Jobs, mut job: Job) -> u8 {
    loop {
        if collect_pipeline(jobs, &mut job, false) {
            return 1;
        }
        if let Some(code) = job.status() {
            return code;
        }
        // A child can raise SIGSTOP without stopping the coordinator. Once
        // all stages are quiescent, surface that stop to the parent shell.
        let Some(signal) = job.stop_signal() else { return 1; };
        if raise(i32::from(signal)).is_err() {
            return 1;
        }
        let group = getpgrp().ok();
        job.resumed(|pid| getpgid(pid).map_or(true, |actual| Some(actual) == group));
    }
}

pub(super) enum Event {
    Finished,
    Stopped,
    Interrupted,
}

pub(super) fn wait(
    jobs: &mut Jobs,
    mut job: Job,
    tty: Option<(Terminal, Termios)>,
    resumed: bool,
    notify: bool,
) -> (u8, Event) {
    let failed = collect_pipeline(jobs, &mut job, notify);
    let stopped = !job.running() && job.stop_signal().is_some();
    let event = if stopped {
        Event::Stopped
    } else if tty.is_some() && job.terminated_by(SIGINT as u8) {
        Event::Interrupted
    } else {
        Event::Finished
    };
    let terminal_result = tty.map_or(Ok(()), |(terminal, shell_modes)| {
        if stopped {
            job.modes = terminal.modes().ok();
            if job.modes.is_none() {
                diagnostic(b"sh", b"", b"cannot save job terminal modes");
            }
        }
        terminal.reclaim().and_then(|()| {
            if stopped || resumed || failed {
                terminal.set_modes(&shell_modes)
            } else {
                Ok(())
            }
        })
    });
    let status = if let Some(status) = job.status() {
        status
    } else if stopped {
        let status = 128 + job.stop_signal().unwrap();
        let id = jobs.retain(job);
        if report(jobs, jobs.get(id).unwrap(), Listing::Default, 2).is_ok() {
            jobs.reported(id);
        }
        status
    } else {
        diagnostic(b"sh", b"", b"cannot wait for foreground job");
        1
    };
    if terminal_result.is_err() {
        diagnostic(b"sh", b"", b"cannot restore shell terminal");
        return (1, event);
    }
    (status, event)
}

pub(super) fn resume<'a>(
    jobs: &mut Jobs,
    terminal: Option<Terminal>,
    job_control: bool,
    notify: bool,
    mut args: impl Iterator<Item = &'a [u8]>,
) -> (u8, Event) {
    if !job_control {
        diagnostic(b"sh", b"fg", b"job control requires the foreground shell");
        return (1, Event::Finished);
    }
    let operand = match args.next() {
        Some(b"--") => args.next(),
        operand => operand,
    };
    if args.next().is_some() {
        diagnostic(b"sh", b"fg", b"expected at most one job ID");
        return (2, Event::Finished);
    }
    let mut job = match take_job(jobs, b"fg", operand) {
        Ok(job) => job,
        Err(status) => return (status, Event::Finished),
    };
    let start = (|| {
        let tty = terminal.map(|terminal| terminal.modes().map(|modes| (terminal, modes))).transpose()?;
        write_all(1, job.command())?;
        write_all(1, b"\n")?;
        if let Some(terminal) = terminal {
            terminal.give_to(job.group.unwrap())?;
        }
        let continue_job: Result<(), u32> = (|| {
            if job.stop_signal().is_some() {
                if let (Some(terminal), Some(modes)) = (terminal, job.modes) {
                    terminal.set_modes(&modes)?;
                }
                continue_group(&mut job)?;
            }
            Ok(())
        })();
        if let (Err(_), Some((terminal, shell_modes))) = (&continue_job, tty) {
            let _ = terminal.reclaim().and_then(|()| terminal.set_modes(&shell_modes));
        }
        continue_job.map(|()| tty)
    })();
    match start {
        Ok(tty) => wait(jobs, job, tty, true, notify),
        Err(_) => {
            jobs.restore(job);
            refresh(jobs);
            diagnostic(b"sh", b"fg", b"cannot continue job in foreground");
            (1, Event::Finished)
        }
    }
}

fn continue_group(job: &mut Job) -> Result<(), u32> {
    let group = job.group.unwrap();
    kill(-group, SIGCONT)?;
    // Exit can replace a pending WCONTINUED notification. A direct child
    // may have left the group before its stop.
    job.resumed(|pid| getpgid(pid).map_or(true, |actual| actual == group));
    job.notice = false;
    Ok(())
}

fn take_job(jobs: &mut Jobs, command: &[u8], operand: Option<&[u8]>) -> Result<Job, u8> {
    refresh(jobs);
    let selected = match operand {
        Some(operand) => jobs.select(operand),
        None => jobs.preferred(None).filter(|&id| {
            command != b"bg" || jobs.get(id).is_some_and(|job| !job.running())
        }),
    };
    if let Some(id) = selected.filter(|&id| jobs.get(id).is_some_and(|job| job.status().is_none())) {
        return Ok(jobs.take(id).unwrap());
    }
    diagnostic(b"sh", command, b"no such unique job");
    Err(1)
}

pub(super) fn resume_background<'a>(
    jobs: &mut Jobs,
    job_control: bool,
    mut args: impl Iterator<Item = &'a [u8]>,
    last: &mut Option<i32>,
) -> u8 {
    if !job_control {
        diagnostic(b"sh", b"bg", b"job control requires the foreground shell");
        return 1;
    }
    let first = match args.next() {
        Some(b"--") => args.next(),
        operand => operand,
    };
    let mut status = resume_background_job(jobs, first, last);
    for operand in args {
        status |= resume_background_job(jobs, Some(operand), last);
    }
    status
}

fn resume_background_job(jobs: &mut Jobs, operand: Option<&[u8]>, last: &mut Option<i32>) -> u8 {
    let mut job = match take_job(jobs, b"bg", operand) {
        Ok(job) => job,
        Err(status) => return status,
    };
    if job.running() {
        jobs.restore(job);
        return 0;
    }
    if continue_group(&mut job).is_err() {
        jobs.restore(job);
        diagnostic(b"sh", b"bg", b"cannot continue job in background");
        return 1;
    }
    *last = Some(job.last_pid());
    let mut digits = [0; 20];
    let output = write_all(1, b"[")
        .and_then(|()| write_all(1, number(job.id as u64, &mut digits)))
        .and_then(|()| write_all(1, b"] "))
        .and_then(|()| write_all(1, job.command()))
        .and_then(|()| write_all(1, b"\n"));
    jobs.restore_background(job);
    u8::from(output.is_err())
}

pub(super) fn hang_up(jobs: &mut Jobs) {
    refresh(jobs);
    for job in jobs.entries().filter(|job| job.stop_signal().is_some()) {
        let group = job.group.unwrap();
        let _ = kill(-group, SIGHUP);
        let _ = kill(-group, SIGCONT);
    }
}

#[derive(Clone, Copy)]
enum Listing {
    Default,
    Long,
    Group,
}

pub(super) fn list<'a>(
    jobs: &mut Jobs,
    mut args: impl Iterator<Item = &'a [u8]>,
) -> u8 {
    let first = args.next();
    let (listing, operand) = match first {
        Some(b"-l") => (Listing::Long, args.next()),
        Some(b"-p") => (Listing::Group, args.next()),
        Some(b"--") => (Listing::Default, args.next()),
        _ => (Listing::Default, first),
    };
    refresh(jobs);
    let result = if let Some(operand) = operand {
        core::iter::once(operand).chain(args).try_for_each(|operand| {
            // Resolve against the live table, including any earlier reports.
            let Some(id) = jobs.select(operand) else {
                diagnostic(b"sh", operand, b"no such unique job");
                return Err(());
            };
            print_job(jobs, id, listing)
        })
    } else {
        (1..=MAX_JOBS).try_for_each(|id| print_job(jobs, id, listing))
    };
    u8::from(result.is_err())
}

fn print_job(jobs: &mut Jobs, id: usize, listing: Listing) -> Result<(), ()> {
    if let Some(job) = jobs.get(id) {
        report(jobs, job, listing, 1).map_err(|_| ())?;
        jobs.reported(id);
    }
    Ok(())
}

fn report(jobs: &Jobs, job: &Job, listing: Listing, fd: i32) -> Result<(), u32> {
    let mut digits = [0; 20];
    if matches!(listing, Listing::Group) {
        write_all(fd, number(job.group.unwrap() as u64, &mut digits))?;
        return write_all(fd, b"\n");
    }
    let current = jobs.preferred(None);
    let marker = if Some(job.id) == current {
        b"] + "
    } else if Some(job.id) == jobs.preferred(current) {
        b"] - "
    } else {
        b"]   "
    };
    let state: &[u8] = match job.stop_signal().map(i32::from) {
        _ if job.running() => b"Running ",
        Some(SIGSTOP) => b"Stopped (SIGSTOP) ",
        Some(SIGTSTP) => b"Stopped (SIGTSTP) ",
        Some(SIGTTIN) => b"Stopped (SIGTTIN) ",
        Some(SIGTTOU) => b"Stopped (SIGTTOU) ",
        _ => b"Stopped ",
    };
    write_all(fd, b"[")?;
    write_all(fd, number(job.id as u64, &mut digits))?;
    write_all(fd, marker)?;
    if matches!(listing, Listing::Long) {
        write_all(fd, number(job.group.unwrap() as u64, &mut digits))?;
        write_all(fd, b" ")?;
    }
    match job.completion() {
        Some((_, signal)) if signal != 0 => {
            write_all(fd, b"Killed(")?;
            let name = signal_name(i32::from(signal)).map_or_else(
                || number(u64::from(signal), &mut digits),
                |name| name.to_bytes(),
            );
            write_all(fd, name)?;
            write_all(fd, b") ")?;
        }
        Some((0, _)) => write_all(fd, b"Done ")?,
        Some((code, _)) => {
            write_all(fd, b"Done(")?;
            write_all(fd, number(code as u64, &mut digits))?;
            write_all(fd, b") ")?;
        }
        None => write_all(fd, state)?,
    }
    write_all(fd, job.command())?;
    write_all(fd, b"\n")
}
