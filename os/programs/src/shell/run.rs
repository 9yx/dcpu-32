//! The DCPU-32 adapter for running scripts and connecting processes.
mod substitution;
mod source;
mod functions;
mod exec;
mod evaluate;
mod command;
mod hash;
mod read;
pub(super) mod traps;
mod wordexp;
mod trace;
pub(super) mod history;
mod aliases;
mod vi;
extern crate alloc;

use alloc::vec::Vec;
use core::{cell::RefCell, sync::atomic::{AtomicBool, Ordering}};
use super::{directory, pathname};
use super::foreground::{self, Event as JobEvent, Launch, Terminal};
use super::jobs::{Job, Jobs, PipelineStatus};
use super::parameters::{Expansion, Positionals};
use super::redirection::{self, Failure, SavedDescriptors};
use super::variables::{split_assignment, valid_name, Bindings, Edits, Variables, WriteError, LINE_ENTRY_BYTES};
use super::{syntax::{self, CaseArms, CommandList, Compound, Documents, ForItems, ForLoop, Here, Link, LoopLists, MAX_COMPOUND_DEPTH, REDIRECT_FDS}, Error, Pipeline};
use super::syntax::{alias::{Aliases, Expanded}, SourceLines};
use crate::{io::{diagnostic, number, read_byte, write_all}, startup::Startup};
#[cfg(target_arch = "dcpu32")]
use dcpu32_user::signal::{signal_bit, sigprocmask, SIG_BLOCK, SIG_SETMASK, SIGCHLD};
use dcpu32_user::signal::{sigaction, SigAction, SA_RESTART, SIGINT, SIGQUIT, SIGTSTP, SIGTTIN, SIGTTOU};
use dcpu32_user::{
    close, dup2, exit, fork, getpid, isatty, pipe, waitpid, EINTR,
};

pub const DEFAULT_PATH: &[u8] = b"PATH=/bin";
const NAME: &[u8] = b"sh";
// A function or sourced input can reopen grammar nesting in a live frame.
const MAX_NESTED_EXECUTION_DEPTH: u8 = MAX_COMPOUND_DEPTH + 1;
static INTERRUPTED: AtomicBool = AtomicBool::new(false);

struct ShellStorage {
    command_hash: RefCell<hash::CommandHash>,
    functions: RefCell<functions::Functions>,
    function_frames: [RefCell<functions::FunctionFrame>; functions::MAX_FUNCTION_DEPTH],
}

// A shell has one execution thread and its signal handlers do not use this
// storage. After fork the child has a private copy, including the borrow
// state of lists and the job table used by inherited execution frames.
struct ShellLocal<T>(T);
unsafe impl<T> Sync for ShellLocal<T> {}

impl<T> core::ops::Deref for ShellLocal<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}

// Keep the zero-filled shell buffers in BSS independently of Jobs' sentinels.
static JOBS: ShellLocal<RefCell<Jobs>> = ShellLocal(RefCell::new(Jobs::new()));
static STORAGE: ShellLocal<ShellStorage> = ShellLocal(ShellStorage {
    command_hash: RefCell::new(hash::CommandHash::new()),
    functions: RefCell::new(functions::Functions::new()),
    function_frames: [const { RefCell::new(functions::FunctionFrame::new()) }; functions::MAX_FUNCTION_DEPTH],
});
type Pipe = (i32, i32);

enum Work<'a> {
    Pipeline(&'a Pipeline),
    Unexpanded(&'a Pipeline),
    AssignmentRedirections { pipeline: &'a Pipeline, stage: usize, fallback: u8 },
    AndOr(&'a [u8]),
    Utility {
        name: &'a [u8],
        args: &'a [&'a [u8]],
        standard_path: bool,
        temporary: Option<&'a Edits>,
    },
}

#[derive(PartialEq, Eq)]
enum Flow {
    Empty,
    Continue,
    NextLine,
    StoppedJob,
    Validate,
    Exit,
    Return,
    Break(u8),
    Repeat(u8),
}

impl Flow {
    fn job(event: JobEvent) -> Self {
        match event {
            JobEvent::Finished => Self::Continue,
            JobEvent::Stopped => Self::StoppedJob,
            JobEvent::Interrupted => Self::NextLine,
        }
    }

    fn next_iteration(self) -> Result<bool, Self> {
        match self {
            Self::Continue | Self::Repeat(1) => Ok(true),
            Self::Break(1) => Ok(false),
            Self::Break(count) => Err(Self::Break(count - 1)),
            Self::Repeat(count) => Err(Self::Repeat(count - 1)),
            interrupted => Err(interrupted),
        }
    }
}

enum CommandInput<'a> {
    Bytes { bytes: core::slice::Iter<'a, u8>, echo_input: bool, aliases_expanded: bool },
    Descriptor(i32),
    File(source::FileInput),
    Dot { file: source::FileInput, fatal: bool },
}

#[derive(Clone, Copy)]
enum InputPass {
    Execute,
    Eval { fatal: bool },
}

impl CommandInput<'_> {
    fn remaining_bytes(&self) -> usize {
        match self {
            Self::Bytes { bytes, .. } => bytes.len(),
            _ => 0,
        }
    }

    fn echoes_input(&self) -> bool {
        !matches!(self, Self::Bytes { echo_input: false, .. })
    }

    fn byte(&mut self, shell: &mut Shell<'_>) -> Result<Option<u8>, u32> {
        match self {
            Self::Bytes { bytes, .. } => Ok(bytes.next().copied()),
            Self::Descriptor(fd) => shell.input_byte(*fd),
            Self::File(file) | Self::Dot { file, .. } => file.byte(),
        }
    }

    // Tablet commands have no interactive terminal input.
    #[cfg(target_arch = "aarch64")]
    fn terminal_eof(&self) -> bool { false }

    #[cfg(target_arch = "dcpu32")]
    fn terminal_eof(&self) -> bool {
        use dcpu32_user::poll::{poll, PollFd};
        use dcpu32_user::termios::ICANON;
        let Self::Descriptor(fd) = *self else { return false };
        // A canonical terminal can return zero for VEOF while still connected.
        // Other inputs, including a disconnected terminal, have reached EOF.
        dcpu32_user::tcgetattr(fd).is_ok_and(|modes| modes.c_lflag & ICANON != 0)
            && poll(&mut [PollFd::new(fd, 0)], 0) == Ok(0)
    }
}

#[cfg(target_arch = "aarch64")]
fn input_byte(fd: i32, _: bool, _: Option<&mut Jobs>) -> Result<Option<u8>, u32> {
    read_byte(fd)
}

#[cfg(target_arch = "dcpu32")]
fn input_byte(fd: i32, interruptible: bool, mut jobs: Option<&mut Jobs>) -> Result<Option<u8>, u32> {
    if !interruptible && jobs.is_none() {
        return read_byte(fd);
    }
    let child = if jobs.is_some() { signal_bit(SIGCHLD).unwrap() } else { 0 };
    let signals = child | if interruptible { signal_bit(SIGINT).unwrap() } else { 0 };
    let mask = sigprocmask(SIG_BLOCK, Some(signals))?;
    let result = (|| {
        // Check the job table with SIGCHLD blocked, then atomically restore
        // the old signal mask while reading so a completion can wake us.
        let temporary = child != 0 && traps::enable_child_read_wakeup()?;
        let result = loop {
            if let Some(jobs) = jobs.as_deref_mut() {
                foreground::notify(jobs);
            }
            if (interruptible && INTERRUPTED.load(Ordering::Relaxed)) || traps::pending(child).is_some() {
                break Err(EINTR);
            }
            let result = dcpu32_user::read_byte_with_sigmask(fd, mask);
            if temporary && traps::take_pending_child()
                && result == Err(EINTR) && traps::pending(u32::MAX).is_none()
            {
                continue;
            }
            break result;
        };
        if temporary {
            sigaction(SIGCHLD, Some(SigAction::DEFAULT))?;
        }
        result
    })();
    sigprocmask(SIG_SETMASK, Some(mask))?;
    if interruptible && INTERRUPTED.load(Ordering::Relaxed) { Err(EINTR) } else { result }
}

enum Invocation<'a> {
    Script(&'a [u8]),
    File(&'a [u8]),
    Stdin(bool),
}

#[derive(Default)]
struct ShortOptions {
    allexport: bool,
    notify: bool,
    ignore_eof: bool,
    nolog: bool,
    hash_all: bool,
    vi_mode: bool,
    noclobber: bool,
    errexit: bool,
    noglob: bool,
    monitor: Option<bool>,
    noexec: bool,
    nounset: bool,
    verbose: bool,
    xtrace: bool,
}

impl ShortOptions {
    const FLAGS: &'static [u8] = b"abCefhmnuvx";

    fn apply(&mut self, word: &[u8]) -> bool {
        let [sign @ (b'-' | b'+'), flags @ ..] = word else { return false };
        if flags.is_empty() || !flags.iter().all(|flag| Self::FLAGS.contains(flag)) {
            return false;
        }
        for &flag in flags {
            self.set(flag, *sign == b'-');
        }
        true
    }

    fn set(&mut self, flag: u8, enabled: bool) {
        if flag == b'm' {
            self.monitor = Some(enabled);
            return;
        }
        let option = match flag {
            b'a' => &mut self.allexport,
            b'b' => &mut self.notify,
            b'C' => &mut self.noclobber,
            b'e' => &mut self.errexit,
            b'f' => &mut self.noglob,
            b'h' => &mut self.hash_all,
            b'n' => &mut self.noexec,
            b'u' => &mut self.nounset,
            b'v' => &mut self.verbose,
            b'x' => &mut self.xtrace,
            _ => unreachable!("validated short shell option"),
        };
        *option = enabled;
    }

    fn set_named(&mut self, name: &[u8], enabled: bool) -> bool {
        let flag = match name {
            b"ignoreeof" => {
                self.ignore_eof = enabled;
                return true;
            }
            b"nolog" => {
                self.nolog = enabled;
                return true;
            }
            b"vi" => {
                self.vi_mode = enabled;
                return true;
            }
            b"allexport" => b'a',
            b"notify" => b'b',
            b"noclobber" => b'C',
            b"errexit" => b'e',
            b"noglob" => b'f',
            b"hashall" => b'h',
            b"monitor" => b'm',
            b"noexec" => b'n',
            b"nounset" => b'u',
            b"verbose" => b'v',
            b"xtrace" => b'x',
            _ => return false,
        };
        self.set(flag, enabled);
        true
    }
}

fn prepare_stdin() -> Result<(), u32> {
    use dcpu32_user::{fcntl, fstat, stat::{S_IFCHR, S_IFIFO, S_IFMT}, EBADF, F_GETFL, F_SETFL, O_NONBLOCK};

    let flags = match fcntl(0, F_GETFL, 0) {
        Ok(flags) => flags as u32,
        Err(EBADF) => return Ok(()),
        Err(error) => return Err(error),
    };
    if flags & O_NONBLOCK != 0 {
        let kind = fstat(0)?.st_mode & S_IFMT;
        if kind == S_IFIFO || (kind == S_IFCHR && isatty(0)?) {
            fcntl(0, F_SETFL, flags & !O_NONBLOCK)?;
        }
    }
    Ok(())
}

pub fn run(start: &Startup<'_>, environment: &[&[u8]]) -> i32 {
    let mut args = start.operands().peekable();
    if args.next_if_eq(&dcpu32_user::wordexp::HELPER_OPTION).is_some() {
        return wordexp::run(environment, args);
    }
    let initial_name = start.name().unwrap_or(NAME);
    let mut short = ShortOptions::default();
    let mut pipefail = false;
    let mut command_mode = false;
    let mut stdin_mode = false;
    let mut force_interactive = false;
    while let Some(flag) = args.peek().copied() {
        if short.apply(flag) {
            args.next();
            continue;
        }
        if let Some(flags) = flag.strip_prefix(b"-").filter(|flags| {
            !flags.is_empty() && flags.iter().filter(|&&flag| flag == b'c').count() <= 1
                && flags.iter().all(|flag| matches!(flag, b'c' | b'i' | b's') || ShortOptions::FLAGS.contains(flag))
        }) {
            for &flag in flags {
                match flag {
                    b'c' => command_mode = true,
                    b'i' => force_interactive = true,
                    b's' => stdin_mode = true,
                    _ => short.set(flag, true),
                }
            }
            args.next();
            continue;
        }
        if !matches!(flag, b"-o" | b"+o") {
            break;
        }
        args.next();
        match args.next() {
            Some(b"pipefail") => pipefail = flag == b"-o",
            Some(name) if short.set_named(name, flag == b"-o") => (),
            _ => return usage(),
        }
    }
    let (invocation, name) = if command_mode {
        args.next_if_eq(&b"--".as_slice());
        let Some(script) = args.next() else { return usage(); };
        (Invocation::Script(script), args.next().unwrap_or(initial_name))
    } else {
        let file = if stdin_mode {
            args.next_if_eq(&b"--".as_slice());
            None
        } else {
            match args.next() {
                Some(b"-" | b"--") => args.next(),
                Some(option) if option.starts_with(b"-") => return usage(),
                file => file,
            }
        };
        if let Some(file) = file {
            (Invocation::File(file), file)
        } else {
            let interactive = force_interactive || (args.peek().is_none()
                && isatty(0).unwrap_or(false) && isatty(2).unwrap_or(false));
            (Invocation::Stdin(interactive), initial_name)
        }
    };
    if prepare_stdin().is_err() {
        diagnostic(NAME, b"", b"cannot prepare standard input");
        return 1;
    }
    let mut initial = Vec::new();
    for arg in args {
        if initial.try_reserve(1).is_err() {
            diagnostic(NAME, b"", b"cannot allocate positional parameters");
            return 126;
        }
        initial.push(arg);
    }
    let mut edits = Edits::new();
    let mut variables = Variables::new(environment, &mut edits);
    let _ = variables.mark(b"OLDPWD");
    if !variables.view().value(b"PWD").is_some_and(crate::pwd::valid_logical) {
        if let Ok(current) = crate::pwd::physical_path() {
            let _ = variables.assign(b"PWD", &current, true);
        } else {
            let _ = variables.unset(b"PWD");
        }
    }
    variables.allexport = short.allexport;
    let pid = getpid().unwrap_or(0);
    if pid == 1 {
        let _ = dcpu32_user::login::record_boot_console();
    }
    let mut jobs = JOBS.borrow_mut();
    let prompt = matches!(invocation, Invocation::Stdin(true));
    let interactive = force_interactive || prompt;
    let mut shell = Shell {
        variables, status: 0,
        line_number: None,
        noclobber: short.noclobber,
        noglob: short.noglob,
        noexec: short.noexec && !interactive,
        monitor: short.monitor.unwrap_or(interactive),
        notify: short.notify,
        ignore_eof: short.ignore_eof,
        nolog: short.nolog,
        hash_all: short.hash_all,
        vi_mode: short.vi_mode,
        pipefail,
        errexit: short.errexit,
        nounset: short.nounset,
        verbose: short.verbose,
        xtrace: short.xtrace,
        testing_status: false,
        status_tested: false,
        terminal: None,
        jobs: &mut jobs,
        last_background: None,
        job_subshell: false,
        loop_depth: 0,
        name,
        pid,
        interactive,
        parameters: Positionals::new(&initial),
        command_depth: 0,
        source_depth: 0,
        function_depth: 0,
        evaluating: false,
        execution_depth: 0,
        signal_prompt: false,
        running_trap: false,
        history: history::History::new(),
        vi_saved: super::vi::Saved::default(),
        vi_search: super::vi::search::Search::new(),
        skip_history: false,
        aliases: Aliases::default(),
        aliases_expanded: false,
    };
    if traps::initialize(shell.interactive, prompt).is_err() {
        diagnostic(NAME, b"", b"cannot read signal dispositions");
        return 1;
    }
    if prompt && shell.prepare_terminal(0).is_err() {
        return 1;
    }
    let status = if interactive && shell.startup_file() == Flow::Exit {
        shell.status
    } else {
        match invocation {
            Invocation::Script(script) => shell.script(script, true, interactive, false),
            Invocation::File(file) => shell.file(file),
            Invocation::Stdin(prompt) => {
                shell.read_commands(CommandInput::Descriptor(0), prompt, interactive);
                shell.status
            }
        }
    };
    shell.status = status;
    shell.run_exit_trap();
    foreground::hang_up(&mut shell.jobs);
    i32::from(shell.status)
}

extern "C" fn interrupt_prompt(signal: i32) {
    if signal == SIGINT {
        INTERRUPTED.store(true, Ordering::Relaxed);
    }
}

fn usage() -> i32 {
    diagnostic(NAME, b"", b"usage: sh [-abCefimnuvx] [-o option] [-s [args] | file [args] | -c command [name [args]]]");
    2
}

struct Shell<'a> {
    variables: Variables<'a>,
    status: u8,
    line_number: Option<u32>,
    noclobber: bool,
    noglob: bool,
    noexec: bool,
    monitor: bool,
    notify: bool,
    ignore_eof: bool,
    nolog: bool,
    hash_all: bool,
    vi_mode: bool,
    pipefail: bool,
    errexit: bool,
    nounset: bool,
    verbose: bool,
    xtrace: bool,
    testing_status: bool,
    // The last status can come from an exempt command inside a compound list.
    status_tested: bool,
    terminal: Option<Terminal>,
    jobs: &'a mut Jobs,
    last_background: Option<i32>,
    job_subshell: bool,
    loop_depth: u8,
    name: &'a [u8],
    pid: u32,
    interactive: bool,
    parameters: Positionals<'a>,
    command_depth: u8,
    source_depth: u8,
    function_depth: u8,
    evaluating: bool,
    execution_depth: u8,
    signal_prompt: bool,
    running_trap: bool,
    history: history::History,
    vi_saved: super::vi::Saved,
    vi_search: super::vi::search::Search,
    skip_history: bool,
    aliases: Aliases,
    aliases_expanded: bool,
}

#[inline(never)]
fn locale_name<'a>(variables: super::variables::View<'a>, category: &[u8]) -> &'a [u8] {
    [b"LC_ALL".as_slice(), category, b"LANG"].into_iter()
        .find_map(|variable| variables.value(variable).filter(|value| !value.is_empty()))
        .unwrap_or(b"C")
}

fn lookup_pattern_locale(
    variables: super::variables::View<'_>, purpose: super::parameters::LocaleUse,
) -> super::syntax::PatternLocale<'static> {
    use dcpu32_user::{ffi::{named_collation_at, named_pattern_ctype_at, CollationProfile}, pattern::PatternCtype};

    let path = variables.value(b"LOCPATH").unwrap_or_default();
    let ctype = named_pattern_ctype_at(locale_name(variables, b"LC_CTYPE"), path).unwrap_or(PatternCtype::PORTABLE);
    let mut locale = super::syntax::PatternLocale { ctype, ..super::syntax::PatternLocale::PORTABLE };
    if matches!(purpose, super::parameters::LocaleUse::Pattern) {
        match named_collation_at(locale_name(variables, b"LC_COLLATE"), path) {
            Ok(profile) => {
                locale.collation = profile.pattern_record();
                if let CollationProfile::Unicode(order, codeset) = profile {
                    locale.path_sort = Some((pathname::sort_unicode, *codeset, *order));
                }
            }
            _ => (),
        }
    }
    locale
}

impl Shell<'_> {
    fn job_control(&self) -> bool {
        self.monitor && !self.job_subshell
    }

    fn asynchronous_notices(&self) -> bool {
        self.notify && self.job_control()
    }

    fn input_byte(&mut self, fd: i32) -> Result<Option<u8>, u32> {
        let watch = self.asynchronous_notices() && self.jobs.has_tracked_children();
        input_byte(fd, self.signal_prompt, watch.then_some(&mut *self.jobs))
    }

    fn expansion<'s>(&'s mut self, evaluate: bool, edits: Option<&'s mut Edits>, here: Option<Here<'s>>) -> Expansion<'s> {
        let allexport = self.variables.allexport;
        let variables = if evaluate {
            self.variables.writable(edits)
        } else {
            Bindings::Read(self.variables.view())
        };
        Expansion {
            status: self.status, last_background: self.last_background,
            line_number: self.line_number,
            name: self.name, pid: self.pid, values: self.parameters.view(),
            interactive: self.interactive, noclobber: self.noclobber, noglob: self.noglob, monitor: self.monitor,
            pipefail: self.pipefail, errexit: self.errexit, nounset: self.nounset, testing_status: self.testing_status,
            ignore_eof: self.ignore_eof,
            nolog: self.nolog,
            hash_all: self.hash_all,
            vi_mode: self.vi_mode,
            notify: self.notify,
            allexport, verbose: self.verbose, xtrace: self.xtrace, checking: false, defer_redirections: true, wordexp: None,
            variables, locale_lookup: Some(lookup_pattern_locale),
            parameter_error: if evaluate { Some(|name, message| diagnostic(NAME, name, message)) } else { None },
            user_home: Some(if evaluate {
                |login, path| crate::accounts::home(login, path).map_err(|_| Error::Limit)
            } else {
                |_, _| Err(Error::Parameter)
            }),
            capture: if evaluate { Some(self.jobs) } else { None }, capture_status: None,
            history: Some(&mut self.history),
            aliases: Some(&mut self.aliases),
            aliases_expanded: self.aliases_expanded,
            command_depth: self.command_depth, here,
            source_depth: self.source_depth,
            function_depth: self.function_depth,
            evaluating: self.evaluating,
            execution_depth: self.execution_depth,
        }
    }

    fn file(&mut self, path: &[u8]) -> u8 {
        match source::open_script(path) {
            Ok(input) => self.read_commands(CommandInput::File(input), false, self.interactive),
            Err(_) => {
                diagnostic(NAME, path, b"cannot open script");
                self.status = 127;
                Flow::Exit
            }
        };
        self.status
    }

    fn script(&mut self, script: &[u8], echo_input: bool, interactive: bool, aliases_expanded: bool) -> u8 {
        self.read_commands(CommandInput::Bytes { bytes: script.iter(), echo_input, aliases_expanded }, false, interactive);
        self.status
    }

    fn prepare_terminal(&mut self, fd: i32) -> Result<(), u32> {
        sigaction(SIGINT, Some(SigAction::handler(interrupt_prompt, 0, 0)))?;
        self.signal_prompt = true;
        self.terminal = Terminal::owned_by_shell(fd);
        if self.terminal.is_some() {
            sigaction(SIGTSTP, Some(SigAction::handler(interrupt_prompt, 0, SA_RESTART)))?;
            for signal in [SIGTTIN, SIGTTOU] {
                sigaction(signal, Some(SigAction::IGNORE))?;
            }
        }
        Ok(())
    }

    fn prompt(&mut self, name: &[u8], default: &[u8], temporary: Option<&Edits>) {
        self.with_prompt(name, default, temporary, |text| { let _ = write_all(2, text); });
    }

    #[inline(never)]
    fn with_prompt(
        &mut self, name: &[u8], default: &[u8], temporary: Option<&Edits>, emit: impl FnOnce(&[u8]),
    ) {
        let mut expansion = self.expansion(false, None, None);
        expansion.aliases_expanded = false;
        let Bindings::Read(view) = expansion.variables else { unreachable!() };
        let view = temporary.map_or(view, |edits| view.with(edits));
        expansion.variables = Bindings::Read(view);
        let Some(template) = view.value(name) else {
            emit(default);
            return;
        };
        let output = syntax::expand_here(template, &mut expansion);
        emit(output.as_deref().unwrap_or(template));
    }

    fn read_commands(&mut self, input: CommandInput<'_>, prompt: bool, interactive: bool) -> Flow {
        self.read_input(input, prompt, interactive, InputPass::Execute, 1, None)
    }

    #[inline(never)]
    fn read_input(
        &mut self, mut input: CommandInput<'_>, prompt: bool, interactive: bool, pass: InputPass,
        mut next_line: u32, original_lines: Option<&SourceLines>,
    ) -> Flow {
        let source_length = input.remaining_bytes();
        let mut command_line = Vec::new();
        let mut lines = SourceLines::new(next_line);
        let mut previous_input = Vec::new();
        let mut executed = false;
        'command: loop {
            if !self.noexec {
                let flow = self.run_pending_traps(interactive);
                if flow != Flow::Continue {
                    return flow;
                }
            }
            if prompt {
                INTERRUPTED.store(false, Ordering::Relaxed);
                foreground::notify(&mut self.jobs);
            }
            command_line.clear();
            lines.reset(next_line);
            let mut continuing = false;
            loop {
                let input_start = command_line.len();
                let source_start = source_length - input.remaining_bytes();
                let mut overflow = false;
                let mut input_trace = (self.verbose && input.echoes_input()).then(trace::Input::new);
                let mut edited = None;
                if prompt {
                    let (name, default) = if continuing { (b"PS2", b"> ") } else { (b"PS1", b"$ ") };
                    if self.vi_mode {
                        if let CommandInput::Descriptor(fd) = input {
                            edited = self.vi_line(fd, name, default, &previous_input);
                        }
                    }
                    if edited.is_none() {
                        self.prompt(name, default, None);
                    }
                }
                let used_editor = edited.is_some();
                let eof = loop {
                    let byte = match edited.take() {
                        Some(Ok(Some(vi::EditedLine::External(mut line)))) => {
                            remember_input_line(&mut previous_input, &line);
                            if !line.ends_with(b"\n") {
                                if line.try_reserve(1).is_err() {
                                    let flow = self.eval_limit(interactive);
                                    if flow != Flow::Continue {
                                        return flow;
                                    }
                                    continue 'command;
                                }
                                line.push(b'\n');
                            }
                            match self.edit_vi_command(&line, interactive) {
                                Flow::Continue | Flow::Validate | Flow::StoppedJob => executed = true,
                                Flow::Empty | Flow::NextLine => (),
                                flow => return flow,
                            }
                            continue 'command;
                        }
                        Some(Ok(Some(vi::EditedLine::Input(line)))) => {
                            if let Some(trace) = &mut input_trace {
                                for &byte in &line { trace.push(byte); }
                            }
                            if command_line.try_reserve(line.len()).is_ok() {
                                command_line.extend_from_slice(&line);
                            } else {
                                overflow = true;
                            }
                            Ok(Some(b'\n'))
                        }
                        Some(Ok(None)) => Ok(None),
                        Some(Err(error)) => Err(error),
                        None => input.byte(self),
                    };
                    if let (Some(trace), Ok(Some(byte))) = (&mut input_trace, &byte) {
                        trace.push(*byte);
                    }
                    match byte {
                        Ok(None) => break true,
                        Ok(Some(b'\n')) => break false,
                        Ok(Some(byte)) if !overflow => {
                            if command_line.try_reserve(1).is_ok() {
                                command_line.push(byte);
                            } else {
                                overflow = true;
                            }
                        }
                        Ok(Some(_)) => (),
                        Err(EINTR) if traps::pending(u32::MAX).is_some() => {
                            let flow = self.run_pending_traps(interactive);
                            if flow != Flow::Continue {
                                return flow;
                            }
                            if used_editor {
                                continue 'command;
                            }
                        }
                        Err(EINTR) if prompt => {
                            INTERRUPTED.store(false, Ordering::Relaxed);
                            self.status = 128 + SIGINT as u8;
                            let _ = write_all(2, b"\n");
                            continue 'command;
                        }
                        Err(EINTR) if interactive && self.interrupted() => return Flow::NextLine,
                        Err(_) => {
                            diagnostic(NAME, b"", b"cannot read commands");
                            return match input {
                                CommandInput::Dot { fatal, .. } => {
                                    self.status = 1;
                                    if fatal { Flow::Exit } else { Flow::Continue }
                                }
                                _ => {
                                    self.status = 128;
                                    Flow::Exit
                                }
                            };
                        }
                    }
                };
                drop(input_trace);
                if let Some(original) = original_lines {
                    let source_end = source_length - input.remaining_bytes();
                    let source_data_end = source_end - usize::from(!eof);
                    if !overflow {
                        overflow = lines.append(original, source_start..source_data_end, input_start).is_err();
                    }
                    next_line = original.number(source_end);
                } else if !eof {
                    next_line = next_line.saturating_add(1);
                }
                if interactive && self.interrupted() {
                    let _ = write_all(2, b"\n");
                    if !prompt {
                        return Flow::NextLine;
                    }
                    continue 'command;
                }
                if prompt && (!eof || command_line.len() > input_start || overflow) {
                    let line = if overflow { b"".as_slice() } else { &command_line[input_start..] };
                    remember_input_line(&mut previous_input, line);
                }
                let validate = self.noexec;
                let aliases_expanded = matches!(&input, CommandInput::Bytes { aliases_expanded: true, .. });
                if prompt {
                    self.skip_history = false;
                    if !validate && !overflow && !command_line.trim_ascii().is_empty() {
                        self.initialize_history();
                    }
                }
                let mut rejected = false;
                let result = if overflow {
                    rejected = true;
                    Err(Error::Limit)
                } else if validate || matches!(pass, InputPass::Eval { .. }) {
                    match self.check_command(&command_line, &lines, aliases_expanded) {
                        Ok(_) if validate => Ok(Flow::Continue),
                        Ok(expanded) => self.expanded_line(&command_line, &lines, expanded.as_ref(), interactive),
                        Err(error) => {
                            rejected = true;
                            Err(error)
                        }
                    }
                } else {
                    self.line(&command_line, &lines, interactive, aliases_expanded)
                };
                if prompt && !validate && !self.skip_history
                    && matches!(&result, Ok(flow) if *flow != Flow::Empty || (used_editor && !command_line.is_empty()))
                {
                    self.history.record(&command_line);
                }
                match result {
                    Ok(Flow::Empty) => (),
                    Ok(Flow::Continue | Flow::Validate | Flow::StoppedJob) => executed = true,
                    Ok(Flow::NextLine) if prompt => (),
                    Ok(flow) => return flow,
                    Err(Error::EscapedNewline) if !eof => {
                        command_line.pop();
                        if lines.reach(command_line.len(), next_line).is_err() {
                            if self.parse_error(Error::Limit, interactive) {
                                return Flow::Exit;
                            }
                            continue 'command;
                        }
                        continuing = true;
                        continue;
                    }
                    Err(Error::Incomplete) if !eof && command_line.try_reserve(1).is_ok() => {
                        command_line.push(b'\n');
                        if lines.reach(command_line.len(), next_line).is_err() {
                            if self.parse_error(Error::Limit, interactive) {
                                return Flow::Exit;
                            }
                            continue 'command;
                        }
                        continuing = true;
                        continue;
                    }
                    Err(error) => {
                        let error = if error == Error::Incomplete && !eof { Error::Limit } else { error };
                        if self.parse_error(error, interactive) || validate {
                            return if rejected && matches!(pass, InputPass::Eval { fatal: false }) {
                                Flow::Continue
                            } else {
                                Flow::Exit
                            };
                        }
                        if !prompt {
                            return Flow::Continue;
                        }
                    }
                }
                if eof {
                    if prompt && self.ignore_eof && input.terminal_eof() {
                        diagnostic(NAME, b"", b"use 'exit' to leave the shell");
                        continue 'command;
                    }
                    return if executed { Flow::Continue } else { Flow::Empty };
                }
                break;
            }
        }
    }

    fn check_command(&self, source: &[u8], lines: &SourceLines, aliases_expanded: bool) -> Result<Option<Expanded>, Error> {
        let expanded = if aliases_expanded { None } else { self.aliases.expand(source, lines)? };
        syntax::validate_input(expanded.as_ref().map_or(source, |expanded| &expanded.source))?;
        Ok(expanded)
    }

    fn line(&mut self, line: &[u8], lines: &SourceLines, interactive: bool, aliases_expanded: bool) -> Result<Flow, Error> {
        let expanded = if aliases_expanded { None } else { self.aliases.expand(line, lines)? };
        self.expanded_line(line, lines, expanded.as_ref(), interactive)
    }

    fn expanded_line(&mut self, line: &[u8], lines: &SourceLines, expanded: Option<&Expanded>, interactive: bool) -> Result<Flow, Error> {
        let (line, lines) = expanded.map_or((line, lines), |expanded| (&expanded.source, &expanded.lines));
        let previous = core::mem::replace(&mut self.aliases_expanded, true);
        let result = self.parsed_line(line, lines, interactive);
        self.aliases_expanded = previous;
        result
    }

    fn parsed_line(&mut self, line: &[u8], lines: &SourceLines, interactive: bool) -> Result<Flow, Error> {
        if !interactive || self.source_depth != 0 || self.function_depth != 0 || self.evaluating {
            foreground::refresh(&mut self.jobs);
        }
        let documents = Documents::with_lines(line, lines);
        let here = Some(documents.root());
        if !syntax::may_have_here_documents(line) {
            if let Some(done) = self.single_line(line, interactive, here)? {
                return Ok(done);
            }
        }
        self.run_input_list(line, interactive, here)
    }

    fn run_input_list(&mut self, line: &[u8], interactive: bool, here: Option<Here<'_>>) -> Result<Flow, Error> {
        let mut list = CommandList::new(line, here);
        if list.next()?.is_none() {
            return Ok(Flow::Empty);
        }
        list.validate()?;
        self.run_list(line, interactive, here)
    }

    // Release the preview pipeline before evaluating any selected clauses.
    #[inline(never)]
    fn single_line(&mut self, line: &[u8], interactive: bool, here: Option<Here<'_>>) -> Result<Option<Flow>, Error> {
        let mut pipeline = Pipeline::empty();
        match pipeline.load_prefix(line, &mut self.expansion(false, None, here)) {
            Ok(boundary) if boundary.ends_line(line, here)? => {
                if pipeline.is_empty() {
                    return Ok(Some(Flow::Empty));
                }
                if !self.noglob {
                    pipeline.expand_paths(pathname::lookup, self.variables.view(), lookup_pattern_locale)?;
                }
                Ok(Some(self.execute_pipeline(&pipeline, &line[..boundary.end], boundary.link == Link::Background,
                    interactive, here, false)))
            }
            // Find the execution scope before performing expansion effects.
            Ok(_) | Err(Error::Parameter) => Ok(None),
            Err(error) => Err(error),
        }
    }

    // The complete list was checked by the outer parser before execution.
    #[inline(never)]
    fn run_list(&mut self, line: &[u8], interactive: bool, here: Option<Here<'_>>) -> Result<Flow, Error> {
        let mut list = CommandList::new(line, here);
        while let Some(first) = list.next()? {
            let mut last = first;
            while last.link.conditional() {
                last = list.next()?.ok_or(Error::Incomplete)?;
            }
            let command = first.through(last, line);
            let background = last.link == Link::Background;
            let flow = if !first.link.conditional() {
                self.run_clause(command, background, interactive, here)?
            } else if background {
                self.status = self.launch(Work::AndOr(command), command, true, interactive, here).0;
                self.finish_pipeline(Flow::Continue, false)
            } else {
                self.run_chain(command, interactive, here)?
            };
            if flow != Flow::Continue {
                return Ok(flow);
            }
        }
        Ok(Flow::Continue)
    }

    #[inline(never)]
    fn run_compound(&mut self, source: &[u8], interactive: bool, here: Option<Here<'_>>) -> Result<Flow, Error> {
        if (self.source_depth != 0 || self.function_depth != 0 || self.evaluating)
            && self.execution_depth >= MAX_NESTED_EXECUTION_DEPTH
        {
            return Err(Error::Limit);
        }
        self.execution_depth += 1;
        let result = self.run_compound_body(source, interactive, here);
        self.execution_depth -= 1;
        result
    }

    fn run_compound_body(&mut self, source: &[u8], interactive: bool, here: Option<Here<'_>>) -> Result<Flow, Error> {
        let mut branches = match Compound::parse(source, here)? {
            Compound::If(branches) => branches,
            Compound::Loop(lists) => {
                self.loop_depth += 1;
                let result = self.run_loop(lists, interactive, here);
                self.loop_depth -= 1;
                return result;
            }
            Compound::Case(case) => return self.run_case(case, interactive, here),
            Compound::Group(body) => return self.run_list(body, interactive, here),
            Compound::For(spec) => {
                self.loop_depth += 1;
                let result = self.run_for(spec, interactive, here);
                self.loop_depth -= 1;
                return result;
            }
        };
        while let Some(branch) = branches.next()? {
            if let Some(condition) = branch.condition {
                let flow = self.with_tested_status(true, |shell| shell.run_list(condition, interactive, here))?;
                if flow != Flow::Continue {
                    return Ok(flow);
                }
                if self.status != 0 {
                    continue;
                }
            }
            return self.run_list(branch.consequent, interactive, here);
        }
        self.status = 0;
        Ok(Flow::Continue)
    }

    #[inline(never)]
    fn run_case(&mut self, mut case: CaseArms<'_>, interactive: bool, here: Option<Here<'_>>) -> Result<Flow, Error> {
        let subject = case.expand_subject(&mut self.expansion(true, None, here))?;
        let subject = subject.as_slice();
        if self.xtrace {
            self.trace_words(Some(2), [b"case".as_slice(), subject, b"in"].into_iter());
        }
        let mut selected = case.select(subject, &mut self.expansion(true, None, here))?;
        let mut result = (0, false);
        while let Some(arm) = selected {
            result = if arm.body.is_empty() {
                (0, false)
            } else {
                let flow = self.run_list(arm.body, interactive, here)?;
                if flow != Flow::Continue {
                    return Ok(flow);
                }
                (self.status, self.status_tested)
            };
            if !arm.fall_through {
                break;
            }
            selected = case.next()?;
        }
        (self.status, self.status_tested) = result;
        Ok(Flow::Continue)
    }

    fn interrupted(&mut self) -> bool {
        if !INTERRUPTED.load(Ordering::Relaxed) {
            return false;
        }
        INTERRUPTED.store(false, Ordering::Relaxed);
        self.status = 128 + SIGINT as u8;
        true
    }

    #[inline(never)]
    fn run_loop(&mut self, lists: LoopLists<'_>, interactive: bool, here: Option<Here<'_>>) -> Result<Flow, Error> {
        let mut last_body_status = (0, false);
        loop {
            if interactive && self.interrupted() {
                return Ok(Flow::NextLine);
            }
            let mut flow = self.with_tested_status(true, |shell| shell.run_list(lists.condition, interactive, here))?;
            if interactive && self.interrupted() {
                return Ok(Flow::NextLine);
            }
            if flow == Flow::Continue {
                if (self.status == 0) == lists.until {
                    break;
                }
                flow = self.run_list(lists.body, interactive, here)?;
                last_body_status = (self.status, self.status_tested);
            }
            match flow.next_iteration() {
                Ok(true) => (),
                Ok(false) => break,
                Err(interrupted) => return Ok(interrupted),
            }
        }
        (self.status, self.status_tested) = last_body_status;
        Ok(Flow::Continue)
    }

    #[inline(never)]
    fn run_for(&mut self, spec: ForLoop<'_>, interactive: bool, here: Option<Here<'_>>) -> Result<Flow, Error> {
        let name = syntax::joined_name(spec.name)?;
        let mut items = ForItems::new();
        let lookup = (!self.noglob).then_some(pathname::lookup as super::syntax::PathLookup);
        items.load(spec.words, &mut self.expansion(true, None, here), lookup)?;
        if self.xtrace {
            self.trace_words(Some(2), [b"for".as_slice(), name.as_ref(), b"in"].into_iter().chain(items.values()));
        }
        let mut result = (0, false);
        for value in items.values() {
            if interactive && self.interrupted() {
                return Ok(Flow::NextLine);
            }
            self.variables.assign(&name, value, false)?;
            let flow = self.run_list(spec.body, interactive, here)?;
            result = (self.status, self.status_tested);
            match flow.next_iteration() {
                Ok(true) => (),
                Ok(false) => break,
                Err(interrupted) => return Ok(interrupted),
            }
        }
        (self.status, self.status_tested) = result;
        Ok(Flow::Continue)
    }

    fn run_chain(&mut self, line: &[u8], interactive: bool, here: Option<Here<'_>>) -> Result<Flow, Error> {
        let mut previous = Link::End;
        let mut list = CommandList::new(line, here);
        while let Some(clause) = list.next()? {
            if previous.allows(self.status) {
                let flow = self.with_tested_status(clause.link.conditional(), |shell| {
                    shell.run_clause(clause.text(line), false, interactive, here)
                })?;
                if flow != Flow::Continue {
                    return Ok(flow);
                }
            }
            previous = clause.link;
        }
        Ok(Flow::Continue)
    }

    #[inline(never)]
    fn run_clause(&mut self, command: &[u8], background: bool, interactive: bool, here: Option<Here<'_>>) -> Result<Flow, Error> {
        let pending = self.run_pending_traps(interactive);
        if pending != Flow::Continue {
            return Ok(pending);
        }
        let mut pipeline = Pipeline::empty();
        let unexpanded = match pipeline.load_single(command, &mut self.expansion(false, None, here)) {
            Ok(()) => false,
            Err(Error::Parameter) => {
                // Find the original stage boundaries without evaluating any words.
                pipeline.load_single(command, &mut Expansion::syntax_at(0, here))?;
                let deferred = background || pipeline.len() > 1;
                if !deferred {
                    self.with_tested_status(pipeline.is_negated(), |shell| {
                        pipeline.load_single(command, &mut shell.expansion(true, None, here))
                    })?;
                }
                deferred
            }
            Err(error) => return Err(error),
        };
        if !unexpanded && !self.noglob {
            pipeline.expand_paths(pathname::lookup, self.variables.view(), lookup_pattern_locale)?;
        }
        let flow = self.execute_pipeline(&pipeline, command, background, interactive, here, unexpanded);
        if flow != Flow::Exit {
            let pending = self.run_pending_traps(interactive);
            if pending != Flow::Continue {
                return Ok(pending);
            }
        }
        if interactive && self.loop_depth != 0 && self.interrupted() {
            return Ok(Flow::NextLine);
        }
        Ok(flow)
    }

    #[inline(never)]
    fn install_redirection(
        &mut self, redirect: syntax::Redirection<'_>, key: Option<usize>, here: Option<Here<'_>>,
    ) -> Result<Option<u8>, Failure> {
        if let Some(key) = key {
            return self.install_document(redirect.fd, key, here).map_err(|error| match error {
                Failure::Io => redirect.io_error(),
                error => error,
            });
        }
        let mut expansion = self.expansion(true, None, here);
        let operand = syntax::expand_redirection(redirect.operand, &mut expansion).map_err(Failure::Expansion)?;
        let status = expansion.capture_status;
        let redirect = syntax::Redirection { operand: &operand, ..redirect };
        redirect.apply(self.noclobber).map_err(|_| redirect.io_error())?;
        Ok(status)
    }

    #[inline(never)]
    fn install_document(&mut self, fd: i32, key: usize, here: Option<Here<'_>>) -> Result<Option<u8>, Failure> {
        let body = here.and_then(|here| here.body(key)).ok_or(Failure::Io)?;
        let source = body.normalize().map_err(Failure::Expansion)?;
        if body.literal {
            redirection::document(fd, &source)?;
            return Ok(None);
        }
        self.install_expanded_document(fd, &source)
    }

    #[inline(never)]
    fn install_expanded_document(&mut self, fd: i32, source: &[u8]) -> Result<Option<u8>, Failure> {
        let documents = Documents::new(source);
        let mut expansion = self.expansion(true, None, Some(documents.root()));
        expansion.aliases_expanded = false;
        let output = syntax::expand_here(source, &mut expansion).map_err(Failure::Expansion)?;
        redirection::document(fd, &output)?;
        Ok(expansion.capture_status)
    }

    fn parse_error(&mut self, error: Error, interactive: bool) -> bool {
        self.status = 2;
        let message = match error {
            Error::Interrupted => {
                self.status = 128 + SIGINT as u8;
                let _ = write_all(2, b"\n");
                return !interactive;
            }
            Error::Capture => b"cannot capture command output".as_slice(),
            Error::Parameter => return !interactive,
            Error::Readonly => b"readonly variable".as_slice(),
            Error::Syntax | Error::BadCharacter => b"syntax error".as_slice(),
            Error::BadValue => b"undefined shell variable",
            Error::CommandSubstitution => b"command substitution is disabled",
            Error::Arithmetic => b"invalid arithmetic expression",
            Error::Incomplete | Error::EscapedNewline => b"syntax error: unexpected end of input",
            Error::Limit => b"command exceeds shell limits",
            Error::Unsupported => b"unsupported shell syntax",
            Error::Alias => b"cannot substitute alias",
        };
        diagnostic(NAME, b"", message);
        !interactive
    }

    fn with_tested_status<T>(&mut self, tested: bool, execute: impl FnOnce(&mut Self) -> T) -> T {
        let saved = self.testing_status;
        self.testing_status |= tested;
        let result = execute(self);
        self.testing_status = saved;
        result
    }

    fn finish_pipeline(&mut self, flow: Flow, inherited_test: bool) -> Flow {
        // Unwind compound commands to their input reader before validating more text.
        if self.noexec && flow == Flow::Continue {
            return Flow::Validate;
        }
        self.status_tested = self.status != 0 && (self.testing_status || inherited_test);
        if matches!(flow, Flow::Continue | Flow::NextLine | Flow::StoppedJob)
            && self.errexit && self.status != 0 && !self.status_tested
        {
            Flow::Exit
        } else {
            flow
        }
    }

    fn execute_pipeline(
        &mut self, pipeline: &Pipeline, line: &[u8], background: bool, interactive: bool,
        here: Option<Here<'_>>, unexpanded: bool,
    ) -> Flow {
        let previous_line = self.line_number;
        if !pipeline.is_empty() {
            self.line_number = pipeline.stage_line(0, line, here).or(previous_line);
        }
        let inline_compound = pipeline.len() == 1 && !background
            && pipeline.compound(0, line).is_some_and(|source| !Compound::requires_subshell(source));
        let flow = self.with_tested_status(pipeline.is_negated(), |shell| {
            shell.status_tested = false;
            let flow = if unexpanded {
                shell.launch_pipeline(Work::Unexpanded(pipeline), line, background, interactive, here)
            } else {
                shell.execute(pipeline, line, background, interactive, here)
            };
            shell.finish_pipeline(flow, inline_compound && shell.status_tested)
        });
        self.line_number = previous_line;
        flow
    }

    fn execute(&mut self, pipeline: &Pipeline, line: &[u8], background: bool, interactive: bool, here: Option<Here<'_>>) -> Flow {
        if pipeline.is_empty() {
            return Flow::Continue;
        }
        if pipeline.len() == 1 && !background {
            if let Some((name, body)) = pipeline.function(0, line) {
                if self.nolog && self.source_depth == 0 && self.function_depth == 0
                    && !self.evaluating && !self.running_trap
                {
                    self.skip_history = true;
                }
                let flow = self.define_function(name, body, here, interactive);
                if pipeline.is_negated() && flow == Flow::Continue {
                    self.status = u8::from(self.status == 0);
                }
                return flow;
            }
            let compound = pipeline.compound(0, line).filter(|source| !Compound::requires_subshell(source));
            let mut args = pipeline.args(0);
            let command = args.next();
            let function = command.filter(|name| !is_special_builtin(name) && functions::defined(name));
            let builtin = command.filter(|name| function.is_none() && is_builtin(name));
            let assignments = pipeline.assignments(0, line);
            let has_assignments = assignments.len() != 0;
            if command.is_none() && compound.is_none() && has_assignments {
                let flow = self.assignment_only(pipeline, line, 0, interactive, here);
                if pipeline.is_negated() && flow == Flow::Continue {
                    self.status = u8::from(self.status == 0);
                }
                return flow;
            }
            if compound.is_some() || function.is_some() || builtin.is_some() {
                let keep_redirects = builtin == Some(b"exec");
                let wrapped_exec = builtin == Some(b"command")
                    && command::keeps_redirects(pipeline.args(0).skip(1));
                let trace = trace::Target::new(self.xtrace, || {
                    pipeline.redirections(0).any(|redirect| redirect.fd == 2)
                });
                let mut saved = SavedDescriptors::new();
                let redirected = redirection::apply(pipeline.redirects(0, Some(line)),
                    |fd| if keep_redirects { Ok(()) } else { saved.save(fd) },
                    |redirect, key| self.install_redirection(redirect, key, here));
                let mut flow = Flow::Continue;
                if redirected.is_ok() {
                    let terminal = self.terminal;
                    if let Some(source) = compound {
                        flow = self.run_compound(source, interactive, here).unwrap_or_else(|error| {
                            if self.parse_error(error, interactive) { Flow::Exit } else { Flow::NextLine }
                        });
                    } else {
                        let result = if let Some(name) = builtin.filter(|name| has_assignments && !is_special_builtin(name)) {
                            self.temporary_builtin(name, args, terminal, assignments, here, trace.fd)
                        } else {
                            self.assign(assignments, keep_redirects, here, trace.fd).map(|_| {
                                if command.is_some() {
                                    self.trace_words(trace.fd, pipeline.args(0));
                                }
                                if let Some(name) = function {
                                    self.invoke_function(name, args, terminal, interactive)
                                } else if let Some(name) = builtin {
                                    self.builtin(name, args, terminal, None, interactive)
                                } else {
                                    unreachable!("inline commands have a function or builtin");
                                }
                            })
                        };
                        flow = result.unwrap_or_else(|error| {
                            if self.parse_error(error, interactive) { Flow::Exit } else { Flow::NextLine }
                        });
                    }
                } else if let Err(Failure::Expansion(error)) = redirected {
                    flow = if self.parse_error(error, interactive) { Flow::Exit } else { Flow::NextLine };
                } else {
                    self.status = 1;
                    if !interactive && builtin.is_some_and(is_special_builtin) {
                        flow = Flow::Exit;
                    }
                }
                let restore = if wrapped_exec && redirected.is_ok() && self.status == 0 {
                    saved.discard()
                } else {
                    saved.restore()
                };
                if restore.is_err() {
                    diagnostic(NAME, b"", b"cannot restore descriptors");
                    self.status = 1;
                    return Flow::Exit;
                }
                if pipeline.is_negated() && flow == Flow::Continue {
                    self.status = u8::from(self.status == 0);
                }
                return flow;
            }
            for assignment in assignments {
                let error = match syntax::assignment_key(assignment) {
                    Ok(name) if self.variables.view().is_readonly(&name) => Error::Readonly,
                    Ok(_) => continue,
                    Err(error) => error,
                };
                return if self.parse_error(error, interactive) { Flow::Exit } else { Flow::NextLine };
            }
        }
        self.launch_pipeline(Work::Pipeline(pipeline), line, background, interactive, here)
    }

    fn assignment_only(
        &mut self, pipeline: &Pipeline, line: &[u8], stage: usize, interactive: bool, here: Option<Here<'_>>,
    ) -> Flow {
        let capture = match self.assign(pipeline.assignments(stage, line), false, here, self.xtrace.then_some(2)) {
            Ok(capture) => capture,
            Err(error) => return if self.parse_error(error, interactive) { Flow::Exit } else { Flow::NextLine },
        };
        let fallback = capture.or(pipeline.capture_status(stage)).unwrap_or(0);
        if pipeline.redirections(stage).next().is_none() {
            self.status = fallback;
            return Flow::Continue;
        }
        self.launch_pipeline(Work::AssignmentRedirections { pipeline, stage, fallback }, line, false, interactive, here)
    }

    fn launch_pipeline(&mut self, work: Work<'_>, line: &[u8], background: bool, interactive: bool, here: Option<Here<'_>>) -> Flow {
        let (status, event) = self.launch(work, line, background, interactive, here);
        self.status = status;
        if matches!(event, JobEvent::Stopped | JobEvent::Interrupted) {
            INTERRUPTED.store(false, Ordering::Relaxed);
        }
        Flow::job(event)
    }

    fn builtin<'a>(
        &mut self,
        name: &[u8],
        args: impl Iterator<Item = &'a [u8]>,
        terminal: Option<Terminal>,
        temporary: Option<&Edits>,
        interactive: bool,
    ) -> Flow {
        self.status = match name {
            b"cd" => directory::cd(args, &mut self.variables, temporary),
            b"pwd" => {
                let view = self.variables.view();
                let view = if let Some(edits) = temporary { view.with(edits) } else { view };
                crate::pwd::run(args, view.value(b"PWD"))
            }
            b":" | b"true" => 0,
            b"false" => 1,
            b"." => return self.dot(args, terminal, interactive, !interactive),
            b"eval" => return self.eval(args, interactive, !interactive),
            b"exec" => return self.exec_builtin(args, interactive, !interactive, temporary),
            b"command" => return self.command_builtin(args, terminal, temporary, interactive, false),
            b"type" => self.type_builtin(args, temporary),
            b"hash" => self.hash_builtin(args, temporary),
            b"return" => return self.return_from_call(args, interactive),
            b"read" => {
                let status = read::run(args, self, temporary);
                if status == 128 + SIGINT as u8 && self.interrupted() {
                    return Flow::NextLine;
                }
                status
            }
            b"getopts" => super::getopts::run(args, self.parameters.view(), &mut self.variables, temporary, self.name),
            b"times" => process_times(args),
            b"trap" => self.trap_builtin(args),
            b"umask" => super::umask::run(args),
            b"ulimit" => super::ulimit::run(args),
            b"test" | b"[" => {
                let view = self.variables.view();
                let view = if let Some(edits) = temporary { view.with(edits) } else { view };
                crate::test_command::run(
                    name, args, locale_name(view, b"LC_COLLATE"), view.value(b"LOCPATH").unwrap_or_default(),
                )
            }
            b"exit" => exit_status(b"exit", args, self.status),
            b"break" | b"continue" => return self.loop_control(name, args),
            b"set" => self.set_option(args, temporary),
            b"shift" => self.shift(args),
            b"export" | b"readonly" => return self.declare(name, args, interactive),
            b"unset" => return self.unset(args, interactive),
            b"jobs" => foreground::list(&mut self.jobs, args),
            b"fg" => {
                let job_control = self.job_control() || terminal.is_some();
                let notify = self.asynchronous_notices();
                let (status, event) = foreground::resume(&mut self.jobs, terminal, job_control, notify, args);
                self.status = status;
                return Flow::job(event);
            }
            b"bg" => {
                let job_control = self.job_control() || terminal.is_some();
                foreground::resume_background(&mut self.jobs, job_control, args, &mut self.last_background)
            }
            b"wait" => {
                let notify = self.asynchronous_notices();
                super::wait::run(&mut self.jobs, args, notify)
            }
            b"fc" => return self.with_script_assignments(b"fc", temporary, |shell| shell.fc_builtin(args, interactive)),
            b"alias" => aliases::define(&mut self.aliases, args),
            b"unalias" => aliases::remove(&mut self.aliases, args),
            b"kill" => {
                foreground::refresh(&mut self.jobs);
                crate::kill_command::run(args, |operand| {
                    let job = self.jobs.get(self.jobs.select(operand)?)?;
                    job.status().is_none().then_some(-job.group?)
                })
            }
            _ => unreachable!(),
        };
        if name == b"exit" { Flow::Exit } else { Flow::Continue }
    }

    fn loop_control<'a>(&mut self, name: &[u8], mut args: impl Iterator<Item = &'a [u8]>) -> Flow {
        let operand = args.next().unwrap_or(b"1");
        let digits = operand.strip_prefix(b"+").unwrap_or(operand);
        let count = digits.iter().try_fold(0u8, |count, &digit| {
            digit.is_ascii_digit().then(|| count.saturating_mul(10).saturating_add(digit - b'0'))
        });
        let Some(count) = count.filter(|&count| count != 0 && args.next().is_none()) else {
            diagnostic(name, operand, b"expected one positive loop count");
            self.status = 2;
            return Flow::Continue;
        };
        self.status = 0;
        let count = count.min(self.loop_depth);
        if count == 0 {
            Flow::Continue
        } else if name == b"break" {
            Flow::Break(count)
        } else {
            Flow::Repeat(count)
        }
    }

    #[inline(never)]
    fn assign<'a>(
        &mut self, words: impl ExactSizeIterator<Item = &'a [u8]>, export: bool,
        here: Option<Here<'_>>, trace_fd: Option<i32>,
    ) -> Result<Option<u8>, Error> {
        if words.len() == 0 {
            return Ok(None);
        }
        let mut buffer = Vec::new();
        let mut capture_status = None;
        for word in words {
            let mut expansion = self.expansion(true, None, here);
            let (name, value, _) = super::syntax::assignment(word, &mut expansion, &mut buffer)?;
            capture_status = expansion.capture_status.or(capture_status);
            self.trace_assignment(trace_fd, &name, value);
            self.variables.assign(&name, value, export)?;
        }
        Ok(capture_status)
    }

    #[inline(never)]
    fn temporary_builtin<'a, 'b>(
        &mut self, name: &'a [u8], args: impl Iterator<Item = &'a [u8]> + Clone,
        terminal: Option<Terminal>, assignments: impl Iterator<Item = &'b [u8]>,
        here: Option<Here<'_>>, trace_fd: Option<i32>,
    ) -> Result<Flow, Error> {
        let mut edits = Edits::new();
        let mut buffer = Vec::new();
        for word in assignments {
            let mut expansion = self.expansion(true, Some(&mut edits), here);
            let (name, value, _) = super::syntax::assignment(word, &mut expansion, &mut buffer)?;
            expansion.variables.assign(&name, value, true)?;
            self.trace_assignment(trace_fd, &name, value);
        }
        self.trace_words(trace_fd, core::iter::once(name).chain(args.clone()));
        Ok(self.builtin(name, args, terminal, Some(&edits), self.interactive))
    }

    fn declare<'a>(&mut self, command: &[u8], args: impl Iterator<Item = &'a [u8]>, interactive: bool) -> Flow {
        let readonly = command == b"readonly";
        let mut args = args.peekable();
        let listing = args.next_if_eq(&b"-p".as_slice()).is_some();
        if listing {
            args.next_if_eq(&b"--".as_slice());
        }
        if listing || args.peek().is_none() {
            if args.next().is_some() {
                diagnostic(command, b"-p", b"unexpected operand");
                return self.builtin_result(2, readonly && !interactive);
            }
            let mut line = [0; LINE_ENTRY_BYTES];
            let view = self.variables.view().at_line(self.line_number, &mut line);
            let failed = if readonly {
                view.readonly_names().any(|(name, value)| write_declaration(b"readonly ", name, value).is_err())
            } else {
                view.exported_names().any(|(name, value)| write_declaration(b"export ", name, value).is_err())
            };
            return self.builtin_result(u8::from(failed), failed && readonly && !interactive);
        }
        args.next_if_eq(&b"--".as_slice());
        let mut status = 0;
        let mut readonly_error = false;
        for arg in args {
            let (name, value) = split_assignment(arg).map_or((arg, None), |(name, value)| (name, Some(value)));
            if !valid_name(name) {
                diagnostic(command, arg, b"invalid variable name");
                status = 1;
                continue;
            }
            let result = match (readonly, value) {
                (true, value) => self.variables.make_readonly(name, value),
                (false, Some(value)) => self.variables.assign(name, value, true),
                (false, None) => self.variables.mark(name),
            };
            if let Err(error) = result {
                diagnostic(command, name, error.message());
                status = 1;
                readonly_error |= error == WriteError::Readonly;
            }
        }
        self.builtin_result(status, status != 0 && !interactive && (readonly || readonly_error))
    }

    fn unset<'a>(&mut self, args: impl Iterator<Item = &'a [u8]>, interactive: bool) -> Flow {
        let mut args = args.peekable();
        let functions = args.next_if_eq(&b"-f".as_slice()).is_some();
        if !functions {
            args.next_if_eq(&b"-v".as_slice());
        }
        args.next_if_eq(&b"--".as_slice());
        let mut status = 0;
        let mut readonly_error = false;
        for name in args {
            if !valid_name(name) {
                diagnostic(b"unset", name, b"invalid name or variable limit");
                status = 1;
            } else if functions {
                STORAGE.functions.borrow_mut().remove(name);
            } else if let Err(error) = self.variables.unset(name) {
                diagnostic(b"unset", name, error.message());
                status = 1;
                readonly_error |= error == WriteError::Readonly;
            }
        }
        self.builtin_result(status, readonly_error && !interactive)
    }

    fn builtin_result(&mut self, status: u8, stop: bool) -> Flow {
        self.status = status;
        if stop { Flow::Exit } else { Flow::Continue }
    }

    fn set_option<'a>(&mut self, args: impl Iterator<Item = &'a [u8]>, temporary: Option<&Edits>) -> u8 {
        let mut args = args.peekable();
        if args.peek().is_none() {
            let mut line = [0; LINE_ENTRY_BYTES];
            let view = self.variables.view();
            let view = temporary.map_or(view, |edits| view.with(edits));
            return list_variables(view.at_line(self.line_number, &mut line));
        }
        let mut short = ShortOptions {
            allexport: self.variables.allexport, noclobber: self.noclobber,
            errexit: self.errexit, noglob: self.noglob, nounset: self.nounset,
            verbose: self.verbose, xtrace: self.xtrace, noexec: self.noexec,
            monitor: Some(self.monitor),
            ignore_eof: self.ignore_eof,
            nolog: self.nolog,
            hash_all: self.hash_all,
            vi_mode: self.vi_mode,
            notify: self.notify,
        };
        let mut pipefail = self.pipefail;
        let mut applied_option = false;
        let mut list_options = false;
        let replace = loop {
            match args.peek().copied() {
                Some(b"--") => {
                    args.next();
                    break true;
                }
                Some(flag) if short.apply(flag) => {
                    args.next();
                }
                Some(flag @ (b"-o" | b"+o")) => {
                    args.next();
                    match args.next() {
                        Some(b"pipefail") => pipefail = flag == b"-o",
                        Some(name) if short.set_named(name, flag == b"-o") => (),
                        None => {
                            list_options = true;
                            break false;
                        }
                        _ => return self.set_usage(),
                    }
                }
                Some(flag) if matches!(flag.first(), Some(b'-' | b'+')) => return self.set_usage(),
                Some(_) => break true,
                None if applied_option => break false,
                None => return self.set_usage(),
            }
            applied_option = true;
        };
        if replace && !self.parameters.replace(args) {
            diagnostic(NAME, b"set", b"cannot allocate positional parameters");
            return 2;
        }
        self.variables.allexport = short.allexport;
        self.noclobber = short.noclobber;
        self.noglob = short.noglob;
        self.noexec = short.noexec && !self.interactive;
        self.monitor = short.monitor.unwrap_or(self.monitor);
        self.ignore_eof = short.ignore_eof;
        self.nolog = short.nolog;
        self.hash_all = short.hash_all;
        self.vi_mode = short.vi_mode;
        self.notify = short.notify;
        self.pipefail = pipefail;
        self.errexit = short.errexit;
        self.nounset = short.nounset;
        self.verbose = short.verbose;
        self.xtrace = short.xtrace;
        if list_options {
            for (name, enabled) in [
                (b"noclobber\n".as_slice(), short.noclobber), (b"noglob\n", short.noglob),
                (b"noexec\n", self.noexec), (b"pipefail\n", pipefail), (b"errexit\n", short.errexit), (b"nounset\n", short.nounset),
                (b"monitor\n", self.monitor), (b"ignoreeof\n", self.ignore_eof),
                (b"nolog\n", self.nolog),
                (b"hashall\n", self.hash_all),
                (b"vi\n", self.vi_mode),
                (b"notify\n", self.notify),
                (b"allexport\n", short.allexport), (b"verbose\n", short.verbose), (b"xtrace\n", short.xtrace),
            ] {
                let prefix = if enabled { b"set -o " } else { b"set +o " };
                if write_all(1, prefix).and_then(|_| write_all(1, name)).is_err() {
                    diagnostic(b"set", b"", b"cannot write options");
                    return 1;
                }
            }
        }
        0
    }

    fn set_usage(&self) -> u8 {
        diagnostic(NAME, b"set", b"expected positional parameters or a supported shell option");
        2
    }

    fn shift<'a>(&mut self, mut args: impl Iterator<Item = &'a [u8]>) -> u8 {
        let argument = args.next().unwrap_or(b"1");
        let count = argument.iter().try_fold(0usize, |value, &digit| {
            if !digit.is_ascii_digit() {
                return None;
            }
            value.checked_mul(10)?.checked_add(usize::from(digit - b'0'))
        });
        if !argument.is_empty() && args.next().is_none()
            && count.is_some_and(|count| self.parameters.shift(count))
        {
            return 0;
        }
        diagnostic(b"shift", argument, b"invalid shift count");
        1
    }

    fn launch(&mut self, work: Work<'_>, line: &[u8], background: bool, interactive: bool, here: Option<Here<'_>>) -> (u8, JobEvent) {
        let job_control = self.job_control();
        let terminal = self.terminal.filter(|_| job_control);
        let foreground_terminal = terminal.filter(|_| !background);
        let foreground = match foreground_terminal.map(|tty| tty.modes().map(|modes| (tty, modes))).transpose() {
            Ok(foreground) => foreground,
            Err(_) => {
                diagnostic(NAME, b"", b"cannot save shell terminal modes");
                return (1, JobEvent::Finished);
            }
        };
        let (n, policy) = match work {
            Work::Pipeline(pipeline) | Work::Unexpanded(pipeline) => (
                pipeline.len(),
                PipelineStatus { pipefail: self.pipefail, negated: pipeline.is_negated() },
            ),
            Work::AssignmentRedirections { .. } | Work::AndOr(_) | Work::Utility { .. } => (1, PipelineStatus::default()),
        };
        if n > dcpu32_user::process::MAX_TASKS {
            diagnostic(NAME, b"", b"pipeline exceeds the system task limit");
            return (1, JobEvent::Finished);
        }
        let mut job_command = Vec::new();
        if job_control {
            let command = line.trim_ascii();
            if job_command.try_reserve_exact(command.len()).is_err() {
                diagnostic(NAME, b"", b"cannot allocate job command");
                return (1, JobEvent::Finished);
            }
            job_command.extend_from_slice(command);
        }
        let mut endpoints = [(0, 0); dcpu32_user::process::MAX_TASKS - 1];
        for i in 0..n - 1 {
            match pipe() {
                Ok(pair) => endpoints[i] = pair,
                Err(_) => {
                    close_pipes(&endpoints[..i], false, false);
                    diagnostic(NAME, b"", b"cannot create pipe");
                    return (1, JobEvent::Finished);
                }
            }
        }
        let pipes = &endpoints[..n - 1];
        if self.hash_all {
            match work {
                Work::Pipeline(pipeline) => {
                    for stage in 0..n {
                        if pipeline.assignments(stage, line).len() == 0
                            && pipeline.redirections(stage).next().is_none()
                        {
                            if let Some(name) = pipeline.args(stage).next().filter(|name| !functions::defined(name)) {
                                self.remember_external_command(name);
                            }
                        }
                    }
                }
                Work::Utility { name, standard_path: false, temporary, .. }
                    if !temporary.is_some_and(Edits::overrides_path) => self.remember_external_command(name),
                _ => (),
            }
        }
        let mut launch = match (job_control || background)
            .then(|| Launch::new(terminal, job_control)).transpose()
        {
            Ok(launch) => launch,
            Err(_) => {
                close_pipes(pipes, false, false);
                diagnostic(NAME, b"", b"cannot prepare pipeline");
                return (1, JobEvent::Finished);
            }
        };
        let mut pids = [0; dcpu32_user::process::MAX_TASKS];
        let mut failed = false;
        // Start consumers first. If a later fork fails, closing the parent's
        // descriptors lets an already-started reader see EOF.
        for stage in (0..n).rev() {
            match fork() {
                Ok(0) => {
                    if traps::enter_child().is_err() {
                        exit(1);
                    }
                    self.signal_prompt = false;
                    self.running_trap = false;
                    if background && !job_control {
                        if [SIGINT, SIGQUIT].into_iter()
                            .any(|signal| sigaction(signal, Some(SigAction::IGNORE)).is_err())
                        {
                            exit(1);
                        }
                    } else if interactive && !traps::ignored(SIGINT) && sigaction(SIGINT, Some(SigAction::DEFAULT)).is_err() {
                        exit(1);
                    }
                    if self.terminal.is_some() && [SIGTSTP, SIGTTIN, SIGTTOU].into_iter()
                        .any(|signal| !traps::ignored(signal) && sigaction(signal, Some(SigAction::DEFAULT)).is_err())
                    {
                        exit(1);
                    }
                    if launch.as_ref().is_some_and(|launch| !launch.wait_in_child()) {
                        exit(1);
                    }
                    match work {
                        Work::Pipeline(pipeline) | Work::Unexpanded(pipeline) => self.child(
                            pipeline, line, pipes, stage, background, matches!(work, Work::Unexpanded(_)), here,
                        ),
                        Work::AssignmentRedirections { pipeline, stage, fallback } => {
                            self.enter_job_subshell();
                            let status = self.child_redirections(pipeline, line, stage, here).unwrap_or(fallback);
                            exit(i32::from(status));
                        }
                        Work::AndOr(source) => self.and_or_child(source, here),
                        Work::Utility { name, args, standard_path, temporary } => {
                            let status = self.replace_with_path(name, args.iter().copied(), standard_path, temporary);
                            exec::report_failure(name, status);
                            exit(i32::from(status));
                        }
                    }
                }
                Ok(pid) => {
                    pids[stage] = pid;
                    if launch.as_mut().is_some_and(|launch| launch.join(pid).is_err()) {
                        diagnostic(NAME, b"", b"cannot group process");
                        failed = true;
                        break;
                    }
                }
                Err(_) => {
                    diagnostic(NAME, b"", b"cannot create process");
                    failed = true;
                    break;
                }
            }
        }
        close_pipes(pipes, false, false);
        let mut launch_interrupted = false;
        if let Some(launch) = &mut launch {
            if !failed {
                if let Err(errno) = launch.release(n, !background) {
                    launch_interrupted = errno == EINTR;
                    if !launch_interrupted {
                        diagnostic(NAME, b"", b"cannot start pipeline");
                    }
                    failed = true;
                }
            }
            launch.close_gate();
        }
        if !failed {
            if background {
                let pid = pids[n - 1];
                self.last_background = Some(pid);
                let group = job_control.then(|| launch.as_ref().unwrap().group());
                let job = Job::new(group, &pids[..n], job_command, policy);
                if group.is_some() {
                    foreground::announce(&mut self.jobs, job);
                } else {
                    self.jobs.retain(job);
                    if interactive {
                        let mut digits = [0; 20];
                        let _ = write_all(2, number(pid as u64, &mut digits));
                        let _ = write_all(2, b"\n");
                    }
                }
                return (0, JobEvent::Finished);
            }
            if let Some(launch) = &launch {
                let job = Job::new(Some(launch.group()), &pids[..n], job_command, policy);
                let notify = self.asynchronous_notices();
                return foreground::wait(&mut self.jobs, job, foreground, false, notify);
            }
            if self.job_subshell {
                let job = Job::new(None, &pids[..n], Vec::new(), policy);
                return (foreground::wait_in_subshell(&mut self.jobs, job), JobEvent::Finished);
            }
        }
        let mut status = 0;
        for &pid in &pids[..n] {
            if pid == 0 {
                continue;
            }
            loop {
                match waitpid(pid, 0) {
                    Ok((_, code)) => status = policy.next_stage(status, super::jobs::exit_status(code)),
                    Err(EINTR) => continue,
                    Err(_) => failed = true,
                }
                break;
            }
        }
        if let Some(launch) = launch {
            if launch.reclaim_terminal().is_err() {
                diagnostic(NAME, b"", b"cannot reclaim terminal");
                return (1, JobEvent::Finished);
            }
        }
        let code = if launch_interrupted {
            128 + SIGINT as u8
        } else if failed {
            1
        } else {
            policy.report(status)
        };
        (code, if launch_interrupted { JobEvent::Interrupted } else { JobEvent::Finished })
    }

    #[inline(never)]
    fn and_or_child(&mut self, source: &[u8], here: Option<Here<'_>>) -> ! {
        if !self.job_control() && empty_input().is_err() {
            diagnostic(NAME, b"", b"cannot replace background stdin");
            exit(1);
        }
        self.enter_job_subshell();
        if let Err(error) = self.run_chain(source, false, here) {
            self.parse_error(error, false);
        }
        self.run_exit_trap();
        exit(i32::from(self.status));
    }

    fn enter_job_subshell(&mut self) {
        self.job_subshell |= self.monitor || self.terminal.is_some();
        self.terminal = None;
        self.loop_depth = 0;
        self.jobs.clear();
        self.history.detach();
    }

    fn child(
        &mut self, pipeline: &Pipeline, line: &[u8], pipes: &[Pipe], stage: usize,
        background: bool, unexpanded: bool, here: Option<Here<'_>>,
    ) -> ! {
        let input = stage.checked_sub(1).map(|i| pipes[i].0);
        let output = pipes.get(stage).map(|pipe| pipe.1);
        if input.is_some_and(|fd| dup2(fd, 0).is_err()) || output.is_some_and(|fd| dup2(fd, 1).is_err()) {
            diagnostic(NAME, b"", b"cannot connect pipe");
            exit(1);
        }
        close_pipes(pipes, input.is_some(), output.is_some());
        if stage == 0 && background && !self.job_control() && empty_input().is_err() {
            diagnostic(NAME, b"", b"cannot replace background stdin");
            exit(1);
        }
        let source = pipeline.stage_source(stage, line);
        self.line_number = pipeline.stage_line(stage, line, here).or(self.line_number);
        if unexpanded {
            self.expand_child_stage(source, here);
        }
        self.child_stage(pipeline, line, stage, here)
    }

    #[inline(never)]
    fn expand_child_stage(&mut self, source: &[u8], here: Option<Here<'_>>) -> ! {
        let mut pipeline = Pipeline::empty();
        let result = pipeline.load_single(source, &mut self.expansion(true, None, here)).and_then(|()| {
            if self.noglob { Ok(()) } else { pipeline.expand_paths(pathname::lookup, self.variables.view(), lookup_pattern_locale) }
        });
        if let Err(error) = result {
            self.parse_error(error, false);
            exit(i32::from(self.status));
        }
        self.child_stage(&pipeline, source, 0, here)
    }

    fn child_stage(&mut self, pipeline: &Pipeline, line: &[u8], stage: usize, here: Option<Here<'_>>) -> ! {
        if let Some((name, body)) = pipeline.function(stage, line) {
            self.define_function(name, body, here, false);
            exit(i32::from(self.status));
        }
        if pipeline.args(stage).next().is_none() && pipeline.compound(stage, line).is_none()
            && pipeline.assignments(stage, line).len() != 0
        {
            self.enter_job_subshell();
            self.assignment_only(pipeline, line, stage, false, here);
            exit(i32::from(self.status));
        }
        let trace = trace::Target::new(self.xtrace, || {
            pipeline.redirections(stage).any(|redirect| redirect.fd == 2)
        });
        let redirection_status = self.child_redirections(pipeline, line, stage, here);
        if let Some(source) = pipeline.compound(stage, line) {
            self.enter_job_subshell();
            if let Err(error) = self.run_compound(source, false, here) {
                self.parse_error(error, false);
            }
            self.run_exit_trap();
            exit(i32::from(self.status));
        }
        let mut args = pipeline.args(stage);
        let command = args.next();
        let function = command.is_some_and(|name| !is_special_builtin(name) && functions::defined(name));
        let capture_status = match self.assign(
            pipeline.assignments(stage, line),
            !function && command.is_some_and(|name| name == b"exec" || !is_special_builtin(name)),
            here,
            trace.fd,
        ) {
            Ok(status) => status,
            Err(error) => {
                self.parse_error(error, false);
                exit(i32::from(self.status));
            }
        };
        let Some(command) = command else {
            exit(i32::from(capture_status.or(redirection_status).or(pipeline.capture_status(stage)).unwrap_or(0)));
        };
        self.trace_words(trace.fd, pipeline.args(stage));
        drop(trace);
        if function {
            self.enter_job_subshell();
            self.invoke_function(command, args, None, false);
            self.run_exit_trap();
            exit(i32::from(self.status));
        }
        if is_builtin(command) {
            if matches!(command, b"." | b"eval" | b"command" | b"fg" | b"bg") {
                self.enter_job_subshell();
            } else if matches!(command, b"jobs" | b"wait" | b"kill" | b"read") {
                self.jobs.clear();
            }
            if command == b"fc" {
                self.history.detach();
            }
            self.loop_depth = 0;
            if command == b"command" {
                self.command_builtin(args, None, None, false, true);
            } else {
                self.builtin(command, args, None, None, false);
            }
            self.run_exit_trap();
            exit(i32::from(self.status));
        }
        let status = self.replace_utility(command, args);
        exec::report_failure(command, status);
        exit(i32::from(status))
    }

    fn child_redirections(
        &mut self, pipeline: &Pipeline, line: &[u8], stage: usize, here: Option<Here<'_>>,
    ) -> Option<u8> {
        match redirection::apply(pipeline.redirects(stage, Some(line)), |_| Ok(()),
            |redirect, key| self.install_redirection(redirect, key, here))
        {
            Ok(status) => status,
            Err(Failure::Io) => exit(1),
            Err(Failure::Expansion(error)) => {
                self.parse_error(error, false);
                exit(i32::from(self.status));
            }
        }
    }
}

fn list_variables(view: super::variables::View<'_>) -> u8 {
    let mut variables = dcpu32_user::allocator::Buffer::new();
    for entry in view.defined_names() {
        if variables.extend(core::slice::from_ref(&entry)).is_err() {
            diagnostic(b"set", b"", b"cannot allocate variable list");
            return 1;
        }
    }
    variables.sort_unstable_by_key(|&(name, _)| name);
    for &(name, value) in variables.iter() {
        if write_declaration(b"", name, Some(value)).is_err() {
            diagnostic(b"set", b"", b"cannot write variable list");
            return 1;
        }
    }
    0
}

fn write_declaration(prefix: &[u8], name: &[u8], value: Option<&[u8]>) -> Result<(), u32> {
    write_all(1, prefix)?;
    write_all(1, name)?;
    if let Some(value) = value {
        write_all(1, b"=")?;
        quote_shell(value, |bytes| write_all(1, bytes))?;
    }
    write_all(1, b"\n")
}

fn quote_shell(value: &[u8], mut write: impl FnMut(&[u8]) -> Result<(), u32>) -> Result<(), u32> {
    write(b"'")?;
    let mut parts = value.split(|&byte| byte == b'\'');
    write(parts.next().unwrap())?;
    for part in parts {
        write(b"'\\''")?;
        write(part)?;
    }
    write(b"'")
}

fn empty_input() -> Result<(), u32> {
    // A pipe without writers gives a private end-of-file descriptor.
    // Explicit pipeline redirections are installed after this default.
    let (reader, writer) = pipe()?;
    close(writer)?;
    if reader != 0 {
        let redirected = dup2(reader, 0);
        let _ = close(reader);
        redirected?;
    }
    Ok(())
}

fn close_pipes(pipes: &[Pipe], keep_input: bool, keep_output: bool) {
    for &(input, output) in pipes {
        for fd in [input, output] {
            if !(keep_input && fd == 0 || keep_output && fd == 1) {
                let _ = close(fd);
            }
        }
    }
}

fn remember_input_line(previous: &mut Vec<u8>, line: &[u8]) {
    previous.clear();
    if !line.contains(&0) && previous.try_reserve(line.len()).is_ok() {
        previous.extend_from_slice(line);
    }
}

fn is_builtin(name: &[u8]) -> bool {
    matches!(name, b"true" | b"false" | b"cd" | b"pwd" | b"jobs" | b"fg" | b"bg" | b"wait" | b"fc" | b"alias" | b"unalias" | b"kill" | b"read" | b"getopts" | b"umask" | b"ulimit" | b"test" | b"[" | b"command" | b"type" | b"hash")
        || is_special_builtin(name)
}

fn is_special_builtin(name: &[u8]) -> bool {
    matches!(name, b":" | b"." | b"eval" | b"exec" | b"return" | b"exit" | b"set" | b"break" | b"continue" | b"shift" | b"export" | b"readonly" | b"unset" | b"times" | b"trap")
}

fn process_times<'a>(mut args: impl Iterator<Item = &'a [u8]>) -> u8 {
    use dcpu32_user::{config::{sysconf, SC_CLK_TCK}, time::times};

    match args.next() {
        None => (),
        Some(b"--") if args.next().is_none() => (),
        _ => {
            diagnostic(b"times", b"", b"usage: times");
            return 2;
        }
    }
    let (Ok((_, usage)), Ok(Some(rate))) = (times(), sysconf(SC_CLK_TCK)) else {
        diagnostic(b"times", b"", b"cannot read process times");
        return 1;
    };
    let rate = rate as u64;
    let counters = [usage.user, usage.system, usage.children_user, usage.children_system];
    let mut digits = [0; 20];
    // Each nonnegative 32-bit counter needs at most ten integral digits.
    let mut report = [0; 96];
    let mut used = 0;
    for (index, ticks) in counters.into_iter().enumerate() {
        let ticks = ticks as u64;
        let seconds = ticks / rate;
        for (value, suffix) in [(seconds / 60, b'm'), (seconds % 60, b'.')] {
            let text = number(value, &mut digits);
            report[used..used + text.len()].copy_from_slice(text);
            used += text.len();
            report[used] = suffix;
            used += 1;
        }
        let mut micros = ticks % rate * 1_000_000 / rate;
        for digit in report[used..used + 6].iter_mut().rev() {
            *digit = b'0' + (micros % 10) as u8;
            micros /= 10;
        }
        used += 6;
        report[used] = b's';
        report[used + 1] = if index % 2 == 0 { b' ' } else { b'\n' };
        used += 2;
    }
    if write_all(1, &report[..used]).is_err() {
        diagnostic(b"times", b"", b"cannot write stdout");
        return 1;
    }
    0
}

fn exit_status<'a>(name: &[u8], mut args: impl Iterator<Item = &'a [u8]>, previous: u8) -> u8 {
    let Some(number) = args.next() else {
        return previous;
    };
    let parsed = number.iter().try_fold(0u8, |n, &digit| {
        if !digit.is_ascii_digit() {
            return None;
        }
        n.checked_mul(10)?.checked_add(digit - b'0')
    });
    if let Some(code) = parsed.filter(|_| !number.is_empty() && args.next().is_none()) {
        return code;
    }
    diagnostic(NAME, name, b"expected an exit status from 0 to 255");
    2
}
