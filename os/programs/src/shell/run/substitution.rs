//! Execute a command substitution and drain its stdout in the parent.
use core::sync::atomic::Ordering;
use dcpu32_user::{close, dup2, exit, fork, pipe, read, waitpid, EINTR};
use dcpu32_user::signal::{sigaction, SigAction, SIGINT};
use super::{syntax::Output, traps, CommandInput, Error, InputPass, Jobs, Positionals, Shell, INTERRUPTED, MAX_NESTED_EXECUTION_DEPTH};
use crate::{io::diagnostic, shell::{jobs, parameters::{CaptureContext, CommandCapture}}};

impl CommandCapture for Jobs {
    #[inline(never)]
    fn run(&mut self, context: CaptureContext<'_, '_>, source: &[u8], output: &mut Output<'_>) -> Result<(usize, u8), Error> {
        if source.is_empty() {
            return Ok((0, 0));
        }
        if (context.source_depth != 0 || context.function_depth != 0 || context.evaluating)
            && context.execution_depth >= MAX_NESTED_EXECUTION_DEPTH
        {
            return Err(Error::Limit);
        }
        let (reader, writer) = pipe().map_err(|_| Error::Capture)?;
        let child = match fork() {
            Ok(0) => {
                let _ = close(reader);
                if writer != 1 {
                    if dup2(writer, 1).is_err() {
                        exit(1);
                    }
                    let _ = close(writer);
                }
                // The job table is now private to the child. Reuse its storage
                // so nested shells do not put another table on the guest stack.
                self.clear();
                run_child(context, source, self);
            }
            Ok(child) => child,
            Err(_) => {
                let _ = close(reader);
                let _ = close(writer);
                return Err(Error::Capture);
            }
        };
        let _ = close(writer);
        let captured = drain(output, |block| read(reader, block));
        let _ = close(reader);
        let status = loop {
            match waitpid(child, 0) {
                Ok((_, status)) => break jobs::exit_status(status),
                Err(EINTR) => continue,
                Err(_) => return Err(Error::Capture),
            }
        };
        if context.interactive && INTERRUPTED.swap(false, Ordering::Relaxed) {
            return Err(Error::Interrupted);
        }
        Ok((captured?, status))
    }
}

#[inline(never)]
fn run_child<'a>(context: CaptureContext<'a, '_>, source: &[u8], jobs: &'a mut Jobs) -> ! {
    INTERRUPTED.store(false, Ordering::Relaxed);
    if traps::enter_child().is_err()
        || (context.interactive && !traps::ignored(SIGINT) && sigaction(SIGINT, Some(SigAction::DEFAULT)).is_err())
    {
        exit(1);
    }
    let mut history = context.history.map_or_else(super::history::History::new, |history| {
        core::mem::replace(history, super::history::History::new())
    });
    history.detach();
    let aliases = context.aliases.map(core::mem::take).unwrap_or_default();
    let aliases_expanded = context.aliases_expanded;
    let mut shell = Shell {
        variables: context.variables.child().unwrap_or_else(|| {
            diagnostic(b"sh", b"", b"command exceeds shell limits");
            exit(2);
        }),
        status: context.status,
        line_number: context.line_number,
        noclobber: context.noclobber,
        noglob: context.noglob,
        noexec: false,
        monitor: context.monitor,
        ignore_eof: context.ignore_eof,
        nolog: context.nolog,
        hash_all: context.hash_all,
        vi_mode: context.vi_mode,
        notify: context.notify,
        pipefail: context.pipefail,
        errexit: context.errexit,
        nounset: context.nounset,
        verbose: context.verbose,
        xtrace: context.xtrace,
        testing_status: context.testing_status,
        status_tested: false,
        terminal: None,
        jobs,
        last_background: context.last_background,
        job_subshell: context.monitor,
        loop_depth: 0,
        name: context.name,
        pid: context.pid,
        interactive: context.interactive,
        parameters: Positionals::inherited(context.values),
        command_depth: context.command_depth + 1,
        source_depth: context.source_depth,
        function_depth: context.function_depth,
        evaluating: context.evaluating,
        execution_depth: context.execution_depth + 1,
        signal_prompt: false,
        running_trap: false,
        history,
        vi_saved: crate::shell::vi::Saved::default(),
        vi_search: crate::shell::vi::search::Search::new(),
        skip_history: false,
        aliases,
        aliases_expanded: false,
    };
    let input = CommandInput::Bytes { bytes: source.iter(), echo_input: false, aliases_expanded };
    shell.read_input(input, false, false, InputPass::Execute, context.line_number.unwrap_or(1), context.source_lines.as_ref());
    shell.run_exit_trap();
    exit(i32::from(shell.status))
}

// Keep newlines pending until a following byte proves they aren't trailing.
// Even after overflow, drain the pipe so the child can finish and be reaped.
#[inline(never)]
fn drain(
    output: &mut Output<'_>, mut read: impl FnMut(&mut [u8]) -> Result<usize, u32>,
) -> Result<usize, Error> {
    let mut block = [0; 512];
    let mut used = 0usize;
    let mut newlines = 0usize;
    let mut overflow = false;
    loop {
        let count = match read(&mut block) {
            Ok(0) => break,
            Ok(count) => count,
            Err(EINTR) => continue,
            Err(_) => return Err(Error::Capture),
        };
        if overflow {
            continue;
        }
        for &byte in &block[..count] {
            match byte {
                0 => (),
                b'\n' => newlines = newlines.saturating_add(1),
                _ => {
                    let len = newlines.saturating_add(1);
                    if let Ok(slot) = output.slot(used, len) {
                        slot[..newlines].fill(b'\n');
                        slot[newlines] = byte;
                        used += len;
                    } else {
                        overflow = true;
                        break;
                    }
                    newlines = 0;
                }
            }
        }
    }
    if overflow { Err(Error::Limit) } else { Ok(used) }
}
