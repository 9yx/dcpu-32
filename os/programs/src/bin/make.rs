#![no_std]
#![no_main]

extern crate alloc;

#[path = "make/build.rs"]
mod build;
#[path = "make/archive.rs"]
mod archive;
#[path = "make/description.rs"]
mod description;
#[path = "make/jobserver.rs"]
mod jobserver;
#[path = "make/signals.rs"]
mod signals;

use alloc::vec::Vec;

use dcpu32_programs::{io::{diagnostic, input, number, write_all}, startup::Startup};
use dcpu32_user::{
    close, getcwd, open, open_mode, pipe2, read, unlink, utimensat, waitpid,

    signal::{kill, SIGTERM},
    spawn::{posix_spawn, FileActions},
    stat::{S_IFDIR, S_IFMT}, stat,
    AT_FDCWD, EINTR, ENOENT, ENOTDIR, O_CLOEXEC, O_CREAT, O_RDONLY, O_WRONLY, PATH_MAX,
};

use build::{Options, Port, Timestamp};
use jobserver::JobServer;
use signals::Signals;
use description::{archive_member, command_assignment, split, Assignment, Automatic, Description, Origin, ParsePort, EXPANSION_BYTES};

dcpu32_programs::entry!(run; allocator);

const NAME: &[u8] = b"make";

#[derive(Default)]
struct Invocation {
    options: Options,
    files: Vec<Vec<u8>>,
    goals: Vec<Vec<u8>>,
    macros: Vec<(Vec<u8>, Assignment, Vec<u8>)>,
    environment_overrides: bool,
    error_policy_explicit: bool,
    dump: bool,
    no_inference_defaults: bool,
}

impl Invocation {
    fn args<'a>(&mut self, args: impl Iterator<Item = &'a [u8]>) -> Result<(), ()> {
        let mut args = args.peekable();
        while let Some(option) = args.next_if(|argument| argument.starts_with(b"-") && argument.len() > 1) {
            if option == b"--" { break; }
            let mut flags = &option[1..];
            while let Some((&flag, rest)) = flags.split_first() {
                flags = rest;
                match flag {
                    b'e' => self.environment_overrides = true,
                    b'i' => self.options.ignore = true,
                    b'k' | b'S' => {
                        self.options.keep_going = flag == b'k';
                        self.error_policy_explicit = true;
                    }
                    b'n' => self.options.dry_run = true,
                    b'p' => self.dump = true,
                    b'q' => self.options.question = true,
                    b'r' => self.no_inference_defaults = true,
                    b's' => self.options.silent = true,
                    b't' => self.options.touch = true,
                    b'j' => {
                        let count = if rest.is_empty() { args.next().ok_or(())? } else { rest };
                        self.options.jobs = core::str::from_utf8(count).map_err(|_| ())?
                            .parse::<usize>().ok().filter(|&value| value > 0).ok_or(())?;
                        break;
                    }
                    b'f' => {
                        let file = if rest.is_empty() { args.next().ok_or(())? } else { rest };
                        self.files.push(file.to_vec());
                        break;
                    }
                    _ => return Err(()),
                }
            }
        }
        for operand in args {
            if let Some((name, operator, value)) = command_assignment(operand) {
                self.macros.push((name.to_vec(), operator, value.to_vec()));
            } else {
                self.goals.push(operand.to_vec());
            }
        }
        Ok(())
    }

    fn makeflags(&self, description: &Description) -> Vec<u8> {
        let mut result = b"MAKEFLAGS=".to_vec();
        let mut flags = Vec::new();
        for (included, flag) in [
            (self.environment_overrides, b'e'), (self.options.ignore, b'i'),
            (self.error_policy_explicit, if self.options.keep_going { b'k' } else { b'S' }),
            (self.options.dry_run, b'n'), (self.options.question, b'q'),
            (self.no_inference_defaults, b'r'), (self.options.silent, b's'), (self.options.touch, b't'),
        ] {
            if included { flags.push(flag); }
        }
        if !flags.is_empty() {
            result.push(b'-');
            result.extend_from_slice(&flags);
        }
        if self.options.jobs != 0 {
            if flags.is_empty() { result.push(b'-'); }
            result.push(b'j');
            result.extend_from_slice(number(self.options.jobs as u64, &mut [0; 20]));
        }
        let mut macros = description.flag_macros().peekable();
        if macros.peek().is_some() {
            if result.len() > b"MAKEFLAGS=".len() { result.push(b' '); }
            result.extend_from_slice(b"--");
        }
        for (name, value, immediate) in macros {
            result.push(b' ');
            result.extend_from_slice(name);
            result.extend_from_slice(if immediate { b"::=" } else { b"=" });
            escape_flag(&mut result, value, immediate);
        }
        result
    }
}

fn flag_operands(flags: &[u8]) -> Vec<Vec<u8>> {
    let mut operands = Vec::new();
    let mut current = Vec::new();
    let mut bytes = flags.iter().copied();
    while let Some(byte) = bytes.next() {
        match byte {
            b'\\' => current.push(bytes.next().unwrap_or(b'\\')),
            b' ' | b'\t' => {
                if !current.is_empty() { operands.push(core::mem::take(&mut current)); }
            }
            _ => current.push(byte),
        }
    }
    if !current.is_empty() { operands.push(current); }
    // Historical MAKEFLAGS can contain a group of options with no leading '-'.
    if let Some(first) = operands.first_mut() {
        if first.iter().all(|byte| b"eikSnpqrst".contains(byte)) {
            first.insert(0, b'-');
        }
    }
    operands
}

fn escape_flag(output: &mut Vec<u8>, input: &[u8], literal: bool) {
    for &byte in input {
        if matches!(byte, b' ' | b'\t' | b'\\') { output.push(b'\\'); }
        if literal && byte == b'$' { output.push(b'$'); }
        output.push(byte);
    }
}

fn run(start: &Startup<'_>) -> i32 {
    let mut invocation = Invocation::default();
    let inherited = start.environment_value(c"MAKEFLAGS")
        .map_or_else(Vec::new, |flags| flag_operands(flags.to_bytes()));
    if invocation.args(inherited.iter().map(Vec::as_slice)).is_err()
        || !invocation.files.is_empty() || !invocation.goals.is_empty()
    {
        diagnostic(NAME, b"MAKEFLAGS", b"invalid inherited options");
        return 2;
    }
    let inherited_jobs = core::mem::take(&mut invocation.options.jobs);
    let inherited_macros = invocation.macros.len();
    if invocation.args(start.operands()).is_err() {
        diagnostic(NAME, b"", b"usage: make [-eiknpqrstS] [-f makefile] [-j maxjobs] [macro=value ...] [target ...]");
        return 2;
    }
    // make, the recipe shell and its utility fill the three tablet slots.
    #[cfg(target_arch = "aarch64")]
    if invocation.options.jobs.max(inherited_jobs) > 1 {
        diagnostic(NAME, b"-j", b"tablet supports one job");
        return 2;
    }
    let inherited_server = start.environment_value(c"DCPU32_MAKE_JOBSERVER")
        .and_then(|value| JobServer::from_environment(value.to_bytes(), inherited_jobs));
    let jobserver = if invocation.options.jobs == 0 && inherited_server.is_some() {
        invocation.options.jobs = inherited_jobs;
        inherited_server
    } else {
        drop(inherited_server);
        if invocation.options.jobs == 0 { invocation.options.jobs = inherited_jobs; }
        match JobServer::create(invocation.options.jobs) {
            Ok(server) => server,
            Err(_) => {
                diagnostic(NAME, b"", b"cannot create jobserver pipe");
                return 2;
            }
        }
    };
    let mut cwd = [0; PATH_MAX];
    let Ok(cwd) = getcwd(&mut cwd) else {
        diagnostic(NAME, b"", b"cannot determine working directory");
        return 2;
    };
    let mut description = Description::default();
    description.define_literal(b"CURDIR", cwd, Origin::Default);
    let executable = start.name().unwrap_or(b"make");
    if !executable.starts_with(b"/") && executable.contains(&b'/') {
        let mut absolute = cwd.to_vec();
        if !absolute.ends_with(b"/") { absolute.push(b'/'); }
        absolute.extend_from_slice(executable);
        description.define_literal(b"MAKE", &absolute, Origin::Default);
    } else {
        description.define_literal(b"MAKE", executable, Origin::Default);
    }
    description.define(b"SHELL", b"/bin/sh", Origin::Default);
    if !invocation.no_inference_defaults {
        for (name, value) in [
            (b"AR".as_slice(), b"ar".as_slice()), (b"ARFLAGS", b"-rv"),
            (b"CC", b"c17"), (b"CFLAGS", b"-O 1"), (b"LDFLAGS", b""),
            (b"YACC", b"yacc"), (b"YFLAGS", b""), (b"LEX", b"lex"), (b"LFLAGS", b""),
            (b"SCCSFLAGS", b""), (b"SCCSGETFLAGS", b"-s"),
        ] {
            description.define(name, value, Origin::Default);
        }
        if description.parse_defaults(include_bytes!("make/defaults.mk")).is_err() {
            diagnostic(NAME, b"", b"invalid built-in rules");
            return 2;
        }
    }
    let environment_origin = if invocation.environment_overrides { Origin::OverrideEnvironment } else { Origin::Environment };
    for entry in start.environment() {
        if let Some((name, value)) = split(entry, b'=') {
            if !matches!(name, b"SHELL" | b"MAKEFLAGS" | jobserver::VARIABLE)
                && (name != b"CURDIR" || invocation.environment_overrides)
            {
                description.define(name, value, environment_origin);
            }
        }
    }
    for (index, (name, operator, value)) in invocation.macros.iter().enumerate() {
        let origin = if index < inherited_macros { Origin::InheritedFlags } else { Origin::CommandLine };
        if let Err(message) = description.assign(name, *operator, value, origin) {
            diagnostic(NAME, name, message);
            return 2;
        }
    }
    let makeflags = invocation.makeflags(&description);
    description.define_literal(b"MAKEFLAGS", &makeflags[b"MAKEFLAGS=".len()..], Origin::CommandLine);
    let mut environment: Vec<_> = start.environment()
        .filter(|entry| !entry.starts_with(b"MAKEFLAGS=") && !entry.starts_with(b"DCPU32_MAKE_JOBSERVER="))
        .collect();
    environment.push(&makeflags);
    let signals = match Signals::install() {
        Ok(signals) => signals,
        Err(_) => {
            diagnostic(NAME, b"", b"cannot initialize signal handling");
            return 2;
        }
    };
    let remove_targets = !(invocation.options.dry_run || invocation.options.question || invocation.dump);
    let update_curdir = !invocation.environment_overrides && start.environment_value(c"CURDIR").is_some();
    let mut port = Guest {
        environment, update_curdir, exports: Ok(Vec::new()), shell: Vec::new(), jobserver, signals, remove_targets, reported_interrupt: false,
    };
    let status = run_build(&mut description, &mut invocation, &mut port);
    port.signals.finish(status, port.reported_interrupt)
}

fn run_build(description: &mut Description, invocation: &mut Invocation, port: &mut Guest<'_>) -> i32 {
    if !load_description(description, invocation, port) {
        return 2;
    }
    if invocation.dump && dump_description(description).is_err() {
        return 2;
    }
    if invocation.goals.is_empty() {
        if let Some(goal) = &description.first_goal {
            invocation.goals.push(goal.clone());
        } else {
            diagnostic(NAME, b"", b"no default target");
            return 2;
        }
    }
    if let Err(message) = port.prepare_recipes(description) {
        diagnostic(NAME, b"SHELL", message);
        return 2;
    }
    build::run(description, &invocation.goals, &invocation.options, port)
}

fn load_description(description: &mut Description, invocation: &Invocation, port: &mut Guest<'_>) -> bool {
    if invocation.files.is_empty() {
        for path in [b"makefile".as_slice(), b"Makefile"] {
            match input(path, read_file) {
                Ok(data) => return parse_description(description, path, &data, &invocation.options, port),
                Err(ENOENT) => (),
                Err(_) => {
                    diagnostic(NAME, path, b"cannot read makefile");
                    return false;
                }
            }
        }
        for path in [
            b"./s.makefile".as_slice(), b"./SCCS/s.makefile", b"./s.Makefile", b"./SCCS/s.Makefile",
        ] {
            match port.file_info(path) {
                Ok(None) => continue,
                Ok(Some(_)) => (),
                Err(()) => {
                    diagnostic(NAME, path, b"cannot stat SCCS makefile");
                    return false;
                }
            }
            let data = port.prepare_recipes(description).and_then(|()| {
                // The operands come from the fixed search list above.
                let mut command = b"exec sccs get -s -p ".to_vec();
                command.extend_from_slice(path);
                let (data, success) = port.capture_shell(&command, false, usize::MAX)?;
                if success { Ok(data) } else { Err(b"SCCS get failed".as_slice()) }
            });
            return match data {
                Ok(data) => parse_description(description, path, &data, &invocation.options, port),
                Err(message) => {
                    diagnostic(NAME, path, message);
                    false
                }
            };
        }
        // Explicit existing file targets are valid even without a makefile.
        return true;
    }
    invocation.files.iter().all(|path| match input(path, read_file) {
        Ok(data) => parse_description(description, path, &data, &invocation.options, port),
        Err(_) => {
            diagnostic(NAME, path, b"cannot read makefile");
            false
        }
    })
}

fn read_file(fd: i32) -> Result<Vec<u8>, u32> {
    let mut data = Vec::new();
    let mut chunk = [0; 4096];
    loop {
        let count = read(fd, &mut chunk)?;
        if count == 0 { return Ok(data); }
        data.try_reserve(count).map_err(|_| dcpu32_user::ENOMEM)?;
        data.extend_from_slice(&chunk[..count]);
    }
}

struct Makefile<'port, 'env> {
    guest: &'port mut Guest<'env>,
    options: &'port Options,
}

impl ParsePort for Makefile<'_, '_> {
    fn include(&mut self, current: &Description, path: &[u8], optional: bool) -> Result<Option<Vec<u8>>, &'static [u8]> {
        self.guest.prepare_recipes(current)?;
        let remade = build::remake_include(current, path, self.options, self.guest);
        if self.guest.signals.interrupted() || (remade.is_err() && !optional) {
            return Err(b"include rule failed");
        }
        let fd = match open(path, O_RDONLY) {
            Ok(fd) => fd,
            Err(_) if optional => return Ok(None),
            Err(_) => {
                diagnostic(NAME, path, b"cannot open include file");
                return Err(b"required include could not be opened");
            }
        };
        let data = read_file(fd);
        let closed = close(fd);
        data.and_then(|data| closed.map(|()| Some(data))).map_err(|_| b"cannot read include file".as_slice())
    }

    fn capture(&mut self, current: &Description, command: &[u8], recursive: bool) -> Result<Vec<u8>, &'static [u8]> {
        self.guest.prepare_recipes(current)?;
        self.guest.capture_shell(command, recursive, EXPANSION_BYTES).map(|(output, _)| output)
    }
}

fn parse_description(description: &mut Description, path: &[u8], data: &[u8], options: &Options, port: &mut Guest<'_>) -> bool {
    let result = description.parse(path, data, &mut Makefile { guest: port, options });
    if port.signals.interrupted() { return false; }
    if let Err(description::FileError { mut path, line, message }) = result {
        let mut digits = [0; 20];
        path.push(b':');
        path.extend_from_slice(number(line as u64, &mut digits));
        diagnostic(NAME, &path, message);
        return false;
    }
    true
}

fn dump_description(description: &Description) -> Result<(), u32> {
    for (name, value) in description.macros() {
        write_all(1, name)?;
        write_all(1, b" = ")?;
        write_all(1, value)?;
        write_all(1, b"\n")?;
    }
    for (target, rule) in description.rules.iter().chain(&description.inference_rules) {
        if rule.applies_to_all && !rule.prerequisites.is_empty() {
            write_all(1, target)?;
            write_all(1, b":\n")?;
        }
        write_all(1, target)?;
        write_all(1, b":")?;
        for dependency in &rule.prerequisites {
            write_all(1, b" ")?;
            write_all(1, dependency)?;
        }
        write_all(1, b"\n")?;
        for recipe in &rule.recipes {
            write_all(1, b"\t")?;
            write_all(1, recipe)?;
            write_all(1, b"\n")?;
        }
    }
    Ok(())
}

struct Guest<'a> {
    environment: Vec<&'a [u8]>,
    update_curdir: bool,
    exports: Result<Vec<Vec<u8>>, &'static [u8]>,
    shell: Vec<u8>,
    jobserver: Option<JobServer>,
    signals: Signals,
    remove_targets: bool,
    reported_interrupt: bool,
}

impl Guest<'_> {
    fn prepare_recipes(&mut self, description: &Description) -> Result<(), &'static [u8]> {
        let shell = description.expand(b"$(SHELL)", Automatic::default())?;
        if shell.is_empty() {
            return Err(b"invalid shell path");
        }
        self.exports = description.command_environment(self.update_curdir).map(|mut exports| {
            exports.retain(|entry| split(entry, b'=').is_some_and(|(name, _)| name != jobserver::VARIABLE));
            exports
        });
        self.shell = shell;
        Ok(())
    }
    fn spawn_shell(
        &self, mode: &[u8], command: &[u8], recursive: bool, actions: &mut FileActions,
    ) -> Result<i32, ()> {
        let args = [self.shell.as_slice(), mode, command];
        let attrs = Some(self.signals.spawn_attributes());
        let exports = self.exports.as_ref().map_err(|message| diagnostic(NAME, b"", message))?;
        let mut environment: Vec<_> = self.environment.iter().copied()
            .filter(|entry| !exports.iter().any(|export| {
                split(export, b'=').is_some_and(|(name, _)| entry.starts_with(name) && entry.get(name.len()) == Some(&b'='))
            }))
            .chain(exports.iter().map(Vec::as_slice))
            .collect();
        let mut jobserver_entry = None;
        if let Some(server) = &self.jobserver {
            if recursive {
                jobserver_entry = Some(server.environment());
            } else {
                server.close_in_child(actions).map_err(|_| ())?;
            }
        }
        if let Some(entry) = &jobserver_entry {
            environment.push(entry);
        }
        posix_spawn(&self.shell, Some(actions), attrs, &args, &environment).map_err(|_| ())
    }

    fn capture_shell(&mut self, command: &[u8], recursive: bool, max_bytes: usize) -> Result<(Vec<u8>, bool), &'static [u8]> {
        self.signals.poll_interrupt().map_err(|_| b"cannot check shell command signals".as_slice())?;
        if self.signals.interrupted() { return Err(b"shell command interrupted"); }
        let (reader, writer) = pipe2(O_CLOEXEC).map_err(|_| b"cannot open shell output pipe".as_slice())?;
        let mut actions = FileActions::new();
        let pid = actions.add_dup2(writer, 1).map_err(|_| ())
            .and_then(|()| self.spawn_shell(b"-c", command, recursive, &mut actions));
        let _ = close(writer);
        let Ok(pid) = pid else {
            let _ = close(reader);
            return Err(b"cannot start shell command");
        };

        let output = self.read_shell_output(reader, max_bytes);
        let _ = close(reader);
        let error = match output {
            Ok(data) => match self.signals.wait() {
                Ok(Some((_, success))) => return Ok((data, success)),
                Ok(None) => b"shell command interrupted".as_slice(),
                Err(_) => return Err(b"cannot wait for shell command"),
            },
            Err(message) => message,
        };
        if self.signals.interrupted() {
            self.signals.forward(pid);
        } else {
            let _ = kill(pid, SIGTERM);
        }
        self.wait_for_interrupted(pid);
        Err(error)
    }

    fn read_shell_output(&mut self, reader: i32, max_bytes: usize) -> Result<Vec<u8>, &'static [u8]> {
        let mut output = Vec::new();
        let mut chunk = [0; 4096];
        #[cfg(target_arch = "dcpu32")]
        let mut fds = [dcpu32_user::poll::PollFd::new(reader, dcpu32_user::poll::POLLIN)];
        loop {
            #[cfg(target_arch = "dcpu32")]
            if !self.signals.wait_readable(&mut fds).map_err(|_| b"cannot wait for shell output".as_slice())? {
                return Err(b"shell command interrupted");
            }
            match read(reader, &mut chunk) {
                Ok(0) => return Ok(output),
                Ok(count) => {
                    if count > max_bytes - output.len() {
                        return Err(b"shell output is too long");
                    }
                    if chunk[..count].contains(&0) {
                        return Err(b"NUL byte in shell output");
                    }
                    output.try_reserve(count).map_err(|_| b"cannot allocate shell output".as_slice())?;
                    output.extend_from_slice(&chunk[..count]);
                }
                Err(EINTR) => (),
                Err(_) => return Err(b"cannot read shell output"),
            }
        }
    }

}

impl Port for Guest<'_> {
    fn modified(&mut self, path: &[u8]) -> Result<Option<Timestamp>, ()> {
        if let Some((archive, member)) = archive_member(path) {
            return archive::modified(archive, member);
        }
        self.file_info(path).map(|info| info.map(|(stamp, _)| stamp))
    }

    fn file_info(&mut self, path: &[u8]) -> Result<Option<(Timestamp, u32)>, ()> {
        match stat(path) {
            Ok(info) => Ok(Some(((info.st_mtim.tv_sec, info.st_mtim.tv_nsec), info.st_mode))),
            Err(ENOENT | ENOTDIR) => Ok(None),
            Err(_) => Err(()),
        }
    }

    fn echo(&mut self, recipe: &[u8]) -> Result<(), ()> {
        write_all(1, recipe).and_then(|()| write_all(1, b"\n")).map_err(|_| ())
    }

    fn start(&mut self, recipe: &[u8], ignore_failure: bool, recursive: bool) -> Result<i32, ()> {
        let mode = if ignore_failure { b"-c".as_slice() } else { b"-ec" };
        self.spawn_shell(mode, recipe, recursive, &mut FileActions::new())
    }

    fn wait(&mut self) -> Result<Option<(i32, bool)>, ()> {
        self.signals.wait().map_err(|_| ())
    }

    fn forward_interrupt(&mut self, pid: i32) {
        self.signals.forward(pid);
    }

    fn wait_for_interrupted(&mut self, pid: i32) -> bool {
        loop {
            match waitpid(pid, 0) {
                Ok(_) => return true,
                Err(EINTR) => (),
                Err(_) => return false,
            }
        }
    }

    fn remove_interrupted(&mut self, target: &[u8], original: Option<Timestamp>) {
        if !self.remove_targets { return; }
        let removed = match archive_member(target) {
            Some((path, member)) => archive::remove_changed(path, member, original),
            None => remove_changed_file(target, original),
        };
        match removed {
            Ok(true) => self.diagnostic(target, b"removed incomplete target after interruption"),
            Ok(false) => return,
            Err(message) => self.diagnostic(target, message),
        }
        self.reported_interrupt = true;
    }

    fn take_token(&mut self) -> Result<bool, ()> {
        self.jobserver.as_ref().map_or(Ok(false), JobServer::take)
    }

    fn return_token(&mut self) -> Result<(), ()> {
        self.jobserver.as_ref().ok_or(())?.release()
    }

    fn touch(&mut self, target: &[u8], quiet: bool) -> Result<(), ()> {
        if !quiet {
            write_all(1, b"touch ").map_err(|_| ())?;
            self.echo(target)?;
        }
        if let Some((archive, member)) = archive_member(target) {
            return archive::touch(archive, member);
        }
        match utimensat(AT_FDCWD, target, None, 0) {
            Ok(()) => Ok(()),
            Err(ENOENT) => {
                let fd = open_mode(target, O_CREAT | O_WRONLY, 0o666).map_err(|_| ())?;
                close(fd).map_err(|_| ())
            }
            Err(_) => Err(()),
        }
    }

    fn diagnostic(&mut self, target: &[u8], message: &[u8]) {
        diagnostic(NAME, target, message);
    }
}

fn remove_changed_file(target: &[u8], original: Option<Timestamp>) -> Result<bool, &'static [u8]> {
    let Ok(current) = stat(target) else { return Ok(false); };
    if current.st_mode & S_IFMT == S_IFDIR || original == Some((current.st_mtim.tv_sec, current.st_mtim.tv_nsec)) {
        return Ok(false);
    }
    match unlink(target) {
        Ok(()) => Ok(true),
        Err(ENOENT) => Ok(false),
        Err(_) => Err(b"cannot remove incomplete target after interruption"),
    }
}
