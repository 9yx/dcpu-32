//! Replace the current guest process with a non-built-in utility.
use dcpu32_user::{execvp_iter, ENOENT, ENOTDIR};
use dcpu32_user::config::{CS_PATH, confstr};
use dcpu32_user::signal::{sigaction, SigAction, SIGTTIN, SIGTTOU};
use super::{diagnostic, traps, Edits, Flow, Shell, Vec, DEFAULT_PATH, LINE_ENTRY_BYTES, NAME};

const TERMINAL_SIGNALS: [i32; 2] = [SIGTTIN, SIGTTOU];
const SAVED_SIGNALS: usize = traps::INTERACTIVE_IGNORES.len() + TERMINAL_SIGNALS.len();

impl Shell<'_> {
    #[inline(never)]
    pub(super) fn replace_utility<'a>(&self, utility: &'a [u8], args: impl Iterator<Item = &'a [u8]>) -> u8 {
        self.replace_with_path(utility, args, false, None)
    }

    #[inline(never)]
    pub(super) fn replace_with_path<'a>(
        &self, utility: &'a [u8], args: impl Iterator<Item = &'a [u8]>,
        standard_path: bool, temporary: Option<&Edits>,
    ) -> u8 {
        let mut argv = Vec::new();
        for argument in core::iter::once(utility).chain(args) {
            if argv.try_reserve(1).is_err() {
                return 126;
            }
            argv.push(argument);
        }
        let mut line = [0; LINE_ENTRY_BYTES];
        let view = self.variables.view();
        let view = if let Some(edits) = temporary { view.with(edits) } else { view };
        let view = view.at_line(self.line_number, &mut line);
        let path = command_path(view.value(b"PATH"), standard_path);
        if !standard_path {
            if let Some(remembered) = self.remembered_command(utility, temporary) {
                // A failed remembered location must fall back to a fresh PATH search.
                let _ = execvp_iter(&remembered, Some(path), argv.iter().copied(), view.environment());
            }
        }
        match execvp_iter(utility, Some(path), argv, view.environment()) {
            Err(ENOENT | ENOTDIR) => 127,
            Err(_) => 126,
            Ok(never) => match never {},
        }
    }

    pub(super) fn exec_builtin<'a>(
        &mut self, args: impl Iterator<Item = &'a [u8]>, interactive: bool, fatal: bool,
        temporary: Option<&Edits>,
    ) -> Flow {
        let mut args = args.peekable();
        let explicit_operand = args.next_if_eq(&b"--".as_slice()).is_some();
        let Some(utility) = args.next() else {
            self.status = 0;
            return Flow::Continue;
        };
        if !explicit_operand && utility.len() > 1 && utility.starts_with(b"-") {
            diagnostic(b"exec", utility, b"invalid option");
            self.status = 2;
        } else {
            self.status = self.exec_from_shell(utility, args, interactive, temporary);
            report_failure(utility, self.status);
        }
        if fatal { Flow::Exit } else { Flow::Continue }
    }

    #[inline(never)]
    fn exec_from_shell<'a>(
        &self, utility: &'a [u8], args: impl Iterator<Item = &'a [u8]>, interactive: bool,
        temporary: Option<&Edits>,
    ) -> u8 {
        let terminal_signals = if interactive && self.terminal.is_some() { &TERMINAL_SIGNALS[..] } else { &[] };
        // A successful replacement keeps ignored dispositions. Only the
        // shell's own ignores need to be removed before replacing its image.
        let mut previous = [None; SAVED_SIGNALS];
        let signals = traps::interactive_ignores().iter().chain(terminal_signals);
        for (slot, &signal) in previous.iter_mut().zip(signals) {
            if traps::ignored(signal) {
                continue;
            }
            let Ok(action) = sigaction(signal, Some(SigAction::DEFAULT)) else {
                restore_signals(previous);
                return 126;
            };
            *slot = Some((signal, action));
        }
        let status = self.replace_with_path(utility, args, false, temporary);
        restore_signals(previous);
        status
    }
}

pub(super) fn command_path(path: Option<&[u8]>, standard: bool) -> &[u8] {
    if standard {
        confstr(CS_PATH).ok().flatten().unwrap_or(&DEFAULT_PATH[5..])
    } else {
        path.unwrap_or(&DEFAULT_PATH[5..])
    }
}

fn restore_signals(previous: [Option<(i32, SigAction)>; SAVED_SIGNALS]) {
    for (signal, action) in previous.into_iter().flatten() {
        let _ = sigaction(signal, Some(action));
    }
}

pub(super) fn report_failure(utility: &[u8], status: u8) {
    diagnostic(NAME, utility, if status == 127 { b"not found" } else { b"cannot execute" });
}
