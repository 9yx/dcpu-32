#![no_std]
#![no_main]

extern crate alloc;

#[path = "find/expression.rs"]
mod expression;

use alloc::vec::Vec;
use dcpu32_programs::{
    accounts, io::{LocalizedConfirmation, diagnostic, read_byte, select_pattern_locale, write_all}, startup::Startup,
};
use dcpu32_user::{
    allocator::Allocator, config::{sysconf, SC_ARG_MAX},
    close, current_umask, execvp_iter, exit, fork, pipe2, waitpid,
    E2BIG, EINTR, EINVAL, EMFILE, ENFILE, ENOENT, O_CLOEXEC,
    ffi::FnmatchLocale,
    pattern::FNM_CASEFOLD,
    signal::{SIGCHLD, SigAction, sigaction},
    stat::{Stat, Timespec, S_IFMT},
    time::{clock_gettime, CLOCK_REALTIME},
    walk::{walk_tree, Control, Visit, FTW_DEPTH, FTW_PHYS},
};
use expression::{Batch, Execution, Instruction, TimeField};

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: Allocator = Allocator;

const NAME: &[u8] = b"find";

#[derive(Clone, Copy, Eq, PartialEq)]
enum Follow {
    None,
    Roots,
    All,
}

fn run(start: &Startup<'_>) -> i32 {
    let args: Vec<_> = start.operands().collect();
    let mut args = &args[..];
    let mut follow = Follow::None;
    while let Some((word, rest)) = args.split_first() {
        if *word == b"--" {
            args = rest;
            break;
        }
        if !word.starts_with(b"-") || word.len() == 1 {
            break;
        }
        for option in &word[1..] {
            follow = match option {
                b'H' => Follow::Roots,
                b'L' => Follow::All,
                _ => return error(word, b"invalid option"),
            }
        }
        args = rest;
    }
    let end = args.iter().position(|word| word.starts_with(b"-") || matches!(*word, b"!" | b"("))
        .unwrap_or(args.len());
    if end == 0 {
        return error(b"", b"missing path operand");
    }
    let (roots, words) = args.split_at(end);
    let Ok(mask) = current_umask() else { return error(b"", b"cannot read file creation mask") };
    let Ok(mut expression) = expression::parse(words, follow != Follow::None, mask).inspect_err(|word| {
        diagnostic(NAME, word, b"invalid expression");
    }) else { return 1 };

    let asks_confirmation = expression.code.iter().any(|op| {
        matches!(op, Instruction::Execute(Execution { confirm: true, .. }))
    });
    let confirmation = if asks_confirmation {
        match LocalizedConfirmation::from_environment(start) {
            Ok(confirmation) => Some(confirmation),
            Err(_) => return error(b"", b"cannot compile affirmative response pattern"),
        }
    } else {
        if expression.code.iter().any(|op| matches!(op, Instruction::Pattern(..))) {
            select_pattern_locale(start);
        }
        None
    };
    // Keep child exit status available to waitpid even when SIGCHLD was ignored.
    let child_action = if expression.code.iter().any(|op| matches!(op, Instruction::Execute(_))) {
        match sigaction(SIGCHLD, Some(SigAction::DEFAULT)) {
            Ok(action) => action,
            Err(_) => return error(b"", b"cannot prepare child status"),
        }
    } else {
        SigAction::DEFAULT
    };
    let environment: Vec<_> = start.environment().collect();
    let mut execution = Context {
        matcher: FnmatchLocale::current(),
        confirmation,
        child_action,
        path: environment.iter().find_map(|entry| entry.strip_prefix(b"PATH=")),
        env_cost: environment.iter().map(|arg| arg_bytes(arg)).sum::<usize>() + 8,
        environment,
        arg_max: sysconf(SC_ARG_MAX).ok().flatten().unwrap_or(0) as usize,
        now: clock_gettime(CLOCK_REALTIME),
        failed: false,
    };
    let flags = expression.flags | if follow == Follow::All { 0 } else { FTW_PHYS };
    for &root in roots {
        let walked = walk_tree(root, flags, follow == Follow::Roots, |pathname, info, visit, position| {
            let pathname = pathname.to_bytes();
            if matches!(visit, Visit::Cycle | Visit::NoStat) {
                execution.failed = true;
                let cause = if visit == Visit::Cycle { b"directory cycle".as_slice() } else { b"cannot stat" };
                diagnostic(NAME, pathname, cause);
                return Control::Continue;
            }
            let base = position.base as usize;
            let mut name = &pathname[base..];
            if let Some(end) = name.iter().rposition(|&byte| byte != b'/') {
                name = &name[..end + 1];
            } else {
                name = b"/";
            }
            match execution.evaluate(&mut expression.code, pathname, name, info) {
                Ok(pruned) => {
                    let prune = pruned && flags & FTW_DEPTH == 0;
                    if visit == Visit::Unreadable && !prune {
                        execution.failed = true;
                        diagnostic(NAME, pathname, b"cannot read directory");
                    }
                    if prune { Control::Prune } else { Control::Continue }
                }
                Err(_) => {
                    diagnostic(NAME, pathname, b"cannot complete action");
                    Control::Stop(1)
                }
            }
        });
        match walked {
            Ok(0) => (),
            Ok(_) => {
                execution.failed = true;
                break;
            }
            Err(_) => {
                execution.failed = true;
                diagnostic(NAME, root, b"cannot walk");
            }
        }
    }
    for instruction in &mut expression.code {
        if let Instruction::Execute(Execution { args, batch: Some(batch), .. }) = instruction {
            execution.flush(args, batch);
        }
    }
    i32::from(execution.failed)
}

fn error(object: &[u8], reason: &[u8]) -> i32 {
    diagnostic(NAME, object, reason);
    1
}

enum Invocation {
    Finished(bool),
    Split,
}

struct Context<'a> {
    matcher: FnmatchLocale,
    confirmation: Option<LocalizedConfirmation>,
    child_action: SigAction,
    environment: Vec<&'a [u8]>,
    path: Option<&'a [u8]>,
    arg_max: usize,
    env_cost: usize,
    now: Result<Timespec, u32>,
    failed: bool,
}

impl Context<'_> {
    fn evaluate(
        &mut self, code: &mut [Instruction<'_>], path: &[u8], name: &[u8], info: &Stat,
    ) -> Result<bool, u32> {
        use Instruction::*;
        let mut pc = 0;
        let mut truth = false;
        let mut prune = false;
        while let Some(op) = code.get_mut(pc) {
            match op {
                And(next) if !truth => { pc = *next; continue; }
                Or(next) if truth => { pc = *next; continue; }
                And(_) | Or(_) => (),
                Not => truth = !truth,
                Literal(value) => truth = *value,
                Pattern(pattern, full, fold) => {
                    truth = self.matcher.matches(pattern, if *full { path } else { name },
                        if *fold { FNM_CASEFOLD } else { 0 })?;
                }
                Type(kind) => truth = info.st_mode & S_IFMT == *kind,
                Links(count) => truth = count.matches(i64::from(info.st_nlink)),
                Size(count, bytes) => {
                    let size = info.st_size.max(0);
                    truth = count.matches(if *bytes { size } else { size / 512 + i64::from(size % 512 != 0) });
                }
                Age(count, field) => {
                    let time = match field {
                        TimeField::Access => info.st_atim,
                        TimeField::Change => info.st_ctim,
                        TimeField::Modification => info.st_mtim,
                    };
                    truth = count.matches(elapsed_days(self.now?, time));
                }
                Perm(mode, subset) => {
                    let actual = info.st_mode & 0o7777;
                    truth = if *subset { actual & *mode == *mode } else { actual == *mode };
                }
                Id(id, user) => truth = *id == if *user { info.st_uid } else { info.st_gid },
                Unmapped(user) => {
                    truth = if *user { !accounts::has_user(info.st_uid) }
                        else { !accounts::has_group(info.st_gid) };
                }
                Newer(reference) => {
                    truth = (info.st_mtim.tv_sec, info.st_mtim.tv_nsec) > (reference.tv_sec, reference.tv_nsec);
                }
                Prune => { prune = true; truth = true; }
                Print(delimiter) => {
                    write_all(1, path)?;
                    write_all(1, &[*delimiter])?;
                    truth = true;
                }
                Execute(action) => truth = self.execute(action, path)?,
            }
            pc += 1;
        }
        Ok(prune)
    }

    fn execute(&mut self, action: &mut Execution<'_>, path: &[u8]) -> Result<bool, u32> {
        if let Some(batch) = &mut action.batch {
            let fixed = self.env_cost + action.args.iter().map(|arg| arg_bytes(arg)).sum::<usize>();
            let cost = arg_bytes(path);
            if fixed + cost > self.arg_max {
                self.failed = true;
                diagnostic(NAME, path, b"command argument list too long");
                return Ok(true);
            }
            if fixed + batch.bytes + cost > self.arg_max {
                self.flush(action.args, batch);
            }
            batch.paths.push(path.to_vec());
            batch.bytes += cost;
            return Ok(true);
        }
        if action.confirm {
            write_all(2, action.args[0])?;
            write_all(2, b" ")?;
            write_all(2, path)?;
            write_all(2, b" ? ")?;
            if !self.confirmation.as_mut().ok_or(EINVAL)?.read_from(0)? {
                return Ok(false);
            }
        }
        let args: Vec<_> = action.args.iter().map(|&arg| if arg == b"{}" { path } else { arg }).collect();
        self.invoke(&args, false).map(|result| matches!(result, Invocation::Finished(true)))
    }

    fn flush(&mut self, prefix: &[&[u8]], batch: &mut Batch) {
        if batch.paths.is_empty() {
            return;
        }
        self.flush_paths(prefix, &batch.paths);
        batch.paths.clear();
        batch.bytes = 0;
    }

    fn flush_paths(&mut self, prefix: &[&[u8]], paths: &[Vec<u8>]) {
        let result = {
            let args: Vec<_> = prefix.iter().copied().chain(paths.iter().map(Vec::as_slice)).collect();
            self.invoke(&args, paths.len() > 1)
        };
        match result {
            Ok(Invocation::Finished(true)) => (),
            Ok(Invocation::Finished(false)) => self.failed = true,
            Ok(Invocation::Split) => {
                let (first, rest) = paths.split_at(paths.len() / 2);
                self.flush_paths(prefix, first);
                self.flush_paths(prefix, rest);
            }
            Err(_) => {
                diagnostic(NAME, prefix[0], b"cannot run command");
                self.failed = true;
            }
        }
    }

    fn invoke(&self, args: &[&[u8]], may_split: bool) -> Result<Invocation, u32> {
        let command = *args.first().ok_or(EINVAL)?;
        // execvp may need extra argv space to invoke the shell for a script.
        // CLOEXEC distinguishes an oversized argv from an executed command's exit status.
        let pipe = if may_split {
            match pipe2(O_CLOEXEC) {
                Ok(ends) => Some(ends),
                Err(EMFILE | ENFILE) => return Ok(Invocation::Split),
                Err(error) => return Err(error),
            }
        } else {
            None
        };
        let child = match fork() {
            Ok(child) => child,
            Err(error) => {
                if let Some((reader, writer)) = pipe {
                    let _ = close(reader);
                    let _ = close(writer);
                }
                return Err(error);
            }
        };
        if child == 0 {
            if let Some((reader, _)) = pipe {
                let _ = close(reader);
            }
            if sigaction(SIGCHLD, Some(self.child_action)).is_err() {
                diagnostic(NAME, command, b"cannot restore child signal action");
                exit(126);
            }
            let error = match execvp_iter(command, self.path, args.iter().copied(), self.environment.iter().copied()) {
                Ok(never) => match never {},
                Err(error) => error,
            };
            if error == E2BIG {
                if !pipe.is_some_and(|(_, writer)| write_all(writer, &[1]).is_ok()) {
                    diagnostic(NAME, command, b"command argument list too long");
                }
            } else {
                diagnostic(NAME, command, b"cannot execute");
            }
            exit(if error == ENOENT { 127 } else { 126 });
        }
        let reported = if let Some((reader, writer)) = pipe {
            let _ = close(writer);
            let reported = loop {
                match read_byte(reader) {
                    Err(EINTR) => continue,
                    result => break result,
                }
            };
            let _ = close(reader);
            reported
        } else {
            Ok(None)
        };
        let status = loop {
            match waitpid(child, 0) {
                Ok((_, status)) => break status,
                Err(EINTR) => (),
                Err(error) => return Err(error),
            }
        };
        Ok(if reported? == Some(1) { Invocation::Split } else { Invocation::Finished(status == 0) })
    }
}

fn arg_bytes(arg: &[u8]) -> usize {
    arg.len() + 1 + size_of::<u32>()
}

fn elapsed_days(now: Timespec, earlier: Timespec) -> i64 {
    let seconds = now.tv_sec.saturating_sub(earlier.tv_sec);
    let fraction = now.tv_nsec.cmp(&earlier.tv_nsec);
    let whole = if seconds > 0 && fraction.is_lt() { seconds - 1 }
        else if seconds < 0 && fraction.is_gt() { seconds + 1 }
        else { seconds };
    whole / 86_400
}
