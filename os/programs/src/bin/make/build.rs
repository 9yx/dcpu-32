//! Evaluate dependency rules and schedule ready recipes through a process port.
use alloc::{collections::BTreeMap, vec::Vec};
use core::task::Poll::{self, Pending, Ready};

use super::description::{archive_member, Automatic, Description, Rule};

pub(super) type Timestamp = (i64, i32);

pub(super) trait Port {
    fn modified(&mut self, path: &[u8]) -> Result<Option<Timestamp>, ()>;
    fn file_info(&mut self, path: &[u8]) -> Result<Option<(Timestamp, u32)>, ()>;
    fn echo(&mut self, recipe: &[u8]) -> Result<(), ()>;
    fn start(&mut self, recipe: &[u8], ignore_failure: bool, recursive: bool) -> Result<i32, ()>;
    fn wait(&mut self) -> Result<Option<(i32, bool)>, ()>;
    fn forward_interrupt(&mut self, pid: i32);
    fn wait_for_interrupted(&mut self, pid: i32) -> bool;
    fn remove_interrupted(&mut self, target: &[u8], original: Option<Timestamp>);
    fn take_token(&mut self) -> Result<bool, ()>;
    fn return_token(&mut self) -> Result<(), ()>;
    fn touch(&mut self, target: &[u8], quiet: bool) -> Result<(), ()>;
    fn diagnostic(&mut self, target: &[u8], message: &[u8]);
}

#[derive(Default)]
pub(super) struct Options {
    pub dry_run: bool,
    pub question: bool,
    pub touch: bool,
    pub silent: bool,
    pub ignore: bool,
    pub keep_going: bool,
    pub jobs: usize,
}

#[derive(Clone, Copy)]
struct ResultStamp {
    stamp: Option<Timestamp>,
    was_outdated: bool,
}

#[derive(Clone, Copy)]
enum State {
    Visiting,
    Running,
    Finished(Result<ResultStamp, ()>),
}

struct Command {
    text: Vec<u8>,
    echo: bool,
    execute: bool,
    ignore: bool,
    recursive: bool,
}

struct Job {
    target: Vec<u8>,
    stamp: Option<Timestamp>,
    phony: bool,
    commands: alloc::vec::IntoIter<Result<Command, &'static [u8]>>,
    pid: i32,
    ignore: bool,
    token: bool,
}

struct Plan<'a> {
    stamp: Option<Timestamp>,
    recover_source: bool,
    rechecked: bool,
    phony: bool,
    dependencies: &'a [Vec<u8>],
    recipes: &'a [Vec<u8>],
    next_dependency: usize,
    failed: bool,
    implicit: Option<Vec<u8>>,
    stem: Option<Vec<u8>>,
}

pub(super) fn run(description: &Description, goals: &[Vec<u8>], options: &Options, port: &mut impl Port) -> i32 {
    let mut build = Build::new(description, options, port);
    let mut out_of_date = false;
    let mut failed = false;
    loop {
        if !failed || options.keep_going {
            for goal in goals {
                match build.visit(goal, 0) {
                    Ready(Ok(result)) => out_of_date |= result.was_outdated,
                    Ready(Err(())) => {
                        failed = true;
                        if !options.keep_going { break; }
                    }
                    Pending if build.limit == 1 => break,
                    Pending => (),
                }
            }
        }
        if build.jobs.is_empty() { break; }
        match build.port.wait() {
            Ok(Some((pid, success))) => failed |= build.reap(pid, success).is_err(),
            Ok(None) => {
                build.cancel();
                return 2;
            }
            Err(()) => {
                build.port.diagnostic(b"", b"cannot wait for recipe processes");
                while let Some(job) = build.jobs.pop() {
                    let _ = build.finish(job, Err(()));
                }
                return 2;
            }
        }
    }
    if failed { 2 } else { i32::from(options.question && out_of_date) }
}

pub(super) fn remake_include(description: &Description, path: &[u8], invocation: &Options, port: &mut impl Port) -> Result<(), ()> {
    let options = Options { silent: invocation.silent, ignore: invocation.ignore, ..Options::default() };
    let mut build = Build::new(description, &options, port);
    if description.rules.contains_key(path)
        || build.infer(path, false).is_some()
        || (description.rules.contains_key(b".DEFAULT".as_slice()) && build.port.modified(path)?.is_none())
    {
        if run(description, &[path.to_vec()], &options, port) != 0 { return Err(()); }
    }
    Ok(())
}

struct Inference<'a> {
    source: Vec<u8>,
    stem: Vec<u8>,
    rule: &'a Rule,
}

struct Build<'a, P> {
    description: &'a Description,
    options: &'a Options,
    port: &'a mut P,
    state: BTreeMap<Vec<u8>, State>,
    plans: BTreeMap<Vec<u8>, Plan<'a>>,
    jobs: Vec<Job>,
    limit: usize,
}

impl<'a, P: Port> Build<'a, P> {
    fn new(description: &'a Description, options: &'a Options, port: &'a mut P) -> Self {
        let limit = if description.rules.contains_key(b".NOTPARALLEL".as_slice()) { 1 } else { options.jobs.max(1) };
        Self { description, options, port, state: BTreeMap::new(), plans: BTreeMap::new(), jobs: Vec::new(), limit }
    }

    fn visit(&mut self, target: &[u8], depth: usize) -> Poll<Result<ResultStamp, ()>> {
        match self.state.get(target) {
            Some(State::Finished(result)) => return Ready(*result),
            Some(State::Running) => return Pending,
            Some(State::Visiting) => return Ready(self.error(target, b"dependency cycle")),
            None => (),
        }
        if depth == 128 {
            return Ready(self.error(target, b"dependency nesting exceeds 128 targets"));
        }
        if target == b".WAIT" {
            return Ready(Ok(ResultStamp { stamp: None, was_outdated: false }));
        }
        let mut plan = match self.plans.remove(target).map_or_else(|| self.plan(target), Ok) {
            Ok(plan) => plan,
            Err(()) => {
                self.state.insert(target.to_vec(), State::Finished(Err(())));
                return Ready(Err(()));
            }
        };
        self.state.insert(target.to_vec(), State::Visiting);
        let result = self.update(target, depth, &mut plan);
        match result {
            Ready(result) => { self.state.insert(target.to_vec(), State::Finished(result)); }
            Pending if matches!(self.state.get(target), Some(State::Visiting)) => {
                self.state.remove(target);
                self.plans.insert(target.to_vec(), plan);
            }
            Pending => (),
        }
        result
    }

    fn plan(&mut self, target: &[u8]) -> Result<Plan<'a>, ()> {
        let archive = archive_member(target);
        if archive.is_none() && target.iter().any(|byte| matches!(byte, b'(' | b')')) {
            return self.error(target, b"invalid archive member target");
        }
        let phony = self.special(b".PHONY", target);
        let (stamp, mode) = if phony {
            (None, 0)
        } else if archive.is_some() {
            (self.stat_target(target)?, 0)
        } else {
            self.port.file_info(target).map_err(|()| self.port.diagnostic(target, b"cannot stat target"))?
                .map_or((None, 0), |(stamp, mode)| (Some(stamp), mode))
        };
        let rule = self.description.rules.get(target);
        let inference = if phony || rule.is_some_and(|entry| !entry.recipes.is_empty()) {
            None
        } else {
            self.infer(target, rule.is_some())
        };
        let recovery = if !phony && archive.is_none() && inference.is_none()
            && rule.is_none_or(|entry| entry.recipes.is_empty() && entry.prerequisites.is_empty())
        {
            self.sccs_recovery(target, stamp, mode)
        } else {
            None
        };
        let unknown = rule.is_none() && inference.is_none() && recovery.is_none() && !phony && stamp.is_none();
        let fallback = if unknown {
            Some(self.description.rules.get(b".DEFAULT".as_slice())
                .ok_or_else(|| self.port.diagnostic(target, b"no rule to make target"))?)
        } else {
            None
        };
        let recipes = rule.filter(|rule| !rule.recipes.is_empty())
            .or(inference.as_ref().map(|inferred| inferred.rule))
            .or(recovery).or(fallback).map_or(&[][..], |rule| rule.recipes.as_slice());
        let dependencies = rule.map_or(&[][..], |rule| rule.prerequisites.as_slice());
        let (implicit, stem) = inference.map_or((None, None), |inferred| {
            (Some(inferred.source), Some(inferred.stem))
        });
        Ok(Plan { stamp, recover_source: recovery.is_some(), rechecked: false, phony, dependencies, recipes, next_dependency: 0, failed: false, implicit, stem })
    }

    fn sccs_recovery(&mut self, target: &[u8], stamp: Option<Timestamp>, mode: u32) -> Option<&'a Rule> {
        let rule = self.description.rules.get(b".SCCS_GET".as_slice()).filter(|rule| !rule.recipes.is_empty())?;
        if mode & 0o222 != 0 { return None; }
        let filename = target.iter().rposition(|&byte| byte == b'/').map_or(0, |index| index + 1);
        let (directory, name) = target.split_at(filename);
        if name.is_empty() { return None; }
        let mut history = directory.to_vec();
        history.extend_from_slice(b"SCCS/s.");
        history.extend_from_slice(name);
        let (history_stamp, _) = self.port.file_info(&history).ok().flatten()?;
        newer_stamp(Some(history_stamp), stamp, false).then_some(rule)
    }

    fn update(&mut self, target: &[u8], depth: usize, plan: &mut Plan<'a>) -> Poll<Result<ResultStamp, ()>> {
        let implicit = plan.implicit.as_ref().filter(|source| !plan.dependencies.contains(source));
        let dependencies = plan.dependencies.iter().chain(implicit);
        let mut waiting = false;
        for prerequisite in dependencies.clone().skip(plan.next_dependency) {
            if prerequisite == b".WAIT" {
                if waiting || plan.failed { break; }
            } else {
                match self.visit(prerequisite, depth + 1) {
                    Ready(Ok(_)) => (),
                    Ready(Err(())) => {
                        plan.failed = true;
                        if !self.options.keep_going { break; }
                    }
                    Pending => {
                        waiting = true;
                        if self.jobs.len() >= self.limit { break; }
                    }
                }
            }
            // Finished prerequisites stay finished across scheduler passes.
            if !waiting { plan.next_dependency += 1; }
        }
        if waiting && (!plan.failed || self.options.keep_going) { return Pending; }
        if plan.failed { return Ready(Err(())); }
        let simulating = self.simulates_updates();
        if !simulating && !plan.phony && !plan.rechecked
            && dependencies.clone().any(|prerequisite| {
                matches!(self.state.get(prerequisite), Some(State::Finished(Ok(result))) if result.was_outdated)
            })
        {
            // A prerequisite's recipe may also have produced or refreshed this target.
            plan.stamp = match self.stat_target(target) {
                Ok(stamp) => stamp,
                Err(()) => return Ready(Err(())),
            };
            plan.rechecked = true;
        }
        let stamp = plan.stamp;
        let archive = archive_member(target);
        let mut newer = Vec::new();
        let mut prerequisites = Vec::new();
        for prerequisite in dependencies.filter(|path| path.as_slice() != b".WAIT") {
            prerequisites.push(prerequisite.as_slice());
            if let Some(State::Finished(Ok(result))) = self.state.get(prerequisite) {
                if stamp.is_none() || result.stamp.is_none() || (simulating && result.was_outdated)
                    || newer_stamp(result.stamp, stamp, archive.is_some() || archive_member(prerequisite).is_some())
                {
                    if !newer.is_empty() { newer.push(b' '); }
                    newer.extend_from_slice(prerequisite);
                }
            }
        }
        if stamp.is_some() && newer.is_empty() && !plan.recover_source {
            return Ready(Ok(ResultStamp { stamp, was_outdated: false }));
        }
        if plan.recipes.is_empty() {
            return Ready(Ok(ResultStamp { stamp, was_outdated: true }));
        }
        if self.jobs.len() >= self.limit || archive.is_some_and(|(path, _)| {
            self.jobs.iter().any(|job| archive_member(&job.target).is_some_and(|(other, _)| path == other))
        }) {
            return Pending;
        }
        let (archive_path, member) = archive.unwrap_or((target, b""));
        let inferred_archive_source = archive.and(plan.implicit.as_deref());
        let automatic = Automatic {
            target: archive_path, member,
            first: plan.implicit.as_deref().or(prerequisites.first().copied())
                .unwrap_or(if self.description.rules.contains_key(target) { b"" } else { target }),
            newer: inferred_archive_source.unwrap_or(&newer),
            prerequisites: &prerequisites, inferred_archive_source, stem: plan.stem.as_deref(),
        };
        // Each invocation already owns one slot, including when its parent is a make.
        let token = if self.jobs.iter().all(|job| job.token) { false } else {
            match self.port.take_token() {
                Ok(true) => true,
                Ok(false) => return Pending,
                Err(()) => return Ready(self.error(target, b"cannot acquire job token")),
            }
        };
        let commands = self.commands(target, plan.recipes, automatic);
        let mut job = Job {
            target: target.to_vec(), stamp, phony: plan.phony, commands: commands.into_iter(),
            pid: 0, ignore: false, token,
        };
        let result = if self.options.touch && !plan.phony
            && self.port.touch(target, self.options.silent || self.special(b".SILENT", target)).is_err()
        {
            self.error(target, b"cannot touch target")
        } else {
            self.advance(&mut job)
        };
        match result {
            Ok(true) => {
                self.jobs.push(job);
                self.state.insert(target.to_vec(), State::Running);
                Pending
            }
            result => Ready(self.finish(job, result.map(|_| ()))),
        }
    }

    fn infer(&mut self, target: &[u8], explicit: bool) -> Option<Inference<'a>> {
        let suffixes = self.description.suffixes();
        let (stem, target_suffix) = if let Some((_, member)) = archive_member(target) {
            let archive = b".a".as_slice();
            if !suffixes.clone().any(|suffix| suffix == archive) { return None; }
            (member.strip_suffix(b".o")?, archive)
        } else {
            let suffix = suffixes.clone().find(|suffix| target.ends_with(suffix));
            let name = target.rsplit(|&byte| byte == b'/').next().unwrap_or(target);
            match suffix {
                Some(suffix) => (&target[..target.len() - suffix.len()], suffix),
                None if !explicit && !name.contains(&b'.') => (target, b"".as_slice()),
                None => return None,
            }
        };
        for source_suffix in suffixes {
            let mut name = source_suffix.to_vec();
            name.extend_from_slice(target_suffix);
            let Some(rule) = self.description.inference_rules.get(&name).filter(|rule| !rule.recipes.is_empty()) else {
                continue;
            };
            let mut source = stem.to_vec();
            source.extend_from_slice(source_suffix);
            if source != target && match self.port.modified(&source) {
                Ok(Some(_)) => true,
                Ok(None) => self.sccs_recovery(&source, None, 0).is_some(),
                Err(()) => false,
            } {
                return Some(Inference { source, stem: stem.to_vec(), rule });
            }
        }
        None
    }

    fn commands(&self, target: &[u8], recipes: &[Vec<u8>], automatic: Automatic<'_>) -> Vec<Result<Command, &'static [u8]>> {
        let silent = self.options.silent || self.special(b".SILENT", target);
        let ignore = self.options.ignore || self.special(b".IGNORE", target);
        let mut commands = Vec::new();
        for recipe in recipes {
            let mut command = recipe.trim_ascii_start();
            let (mut quiet, mut tolerate, mut force) = (false, ignore, false);
            loop {
                match command.first() {
                    Some(b'@') => quiet = true,
                    Some(b'-') => tolerate = true,
                    Some(b'+') => force = true,
                    _ => break,
                }
                command = command[1..].trim_ascii_start();
            }
            if (self.options.question || self.options.touch) && !force { continue; }
            let (mut text, invokes_make) = match self.description.expand_recipe(command, automatic) {
                Ok(expansion) => expansion,
                Err(message) => {
                    commands.push(Err(message));
                    break;
                }
            };
            strip_continuation_tabs(&mut text);
            if !text.trim_ascii().is_empty() {
                commands.push(Ok(Command {
                    text, echo: !silent && (!quiet || self.options.dry_run),
                    execute: force || invokes_make || !self.options.dry_run,
                    ignore: tolerate, recursive: force || invokes_make,
                }));
            }
        }
        commands
    }

    fn advance(&mut self, job: &mut Job) -> Result<bool, ()> {
        for command in job.commands.by_ref() {
            let command = command.map_err(|message| self.port.diagnostic(&job.target, message))?;
            if command.echo && self.port.echo(&command.text).is_err() {
                return self.error(&job.target, b"cannot write recipe");
            }
            if !command.execute { continue; }
            match self.port.start(&command.text, command.ignore, command.recursive) {
                Ok(pid) => {
                    job.pid = pid;
                    job.ignore = command.ignore;
                    return Ok(true);
                }
                Err(()) if command.ignore => (),
                Err(()) => return self.error(&job.target, b"recipe failed"),
            }
        }
        Ok(false)
    }

    fn finish(&mut self, job: Job, result: Result<(), ()>) -> Result<ResultStamp, ()> {
        if job.token && self.port.return_token().is_err() {
            return self.error(&job.target, b"cannot return job token");
        }
        result?;
        let stamp = if job.phony || self.simulates_updates() {
            job.stamp
        } else {
            self.stat_target(&job.target)?
        };
        Ok(ResultStamp { stamp, was_outdated: true })
    }

    fn cancel(&mut self) {
        for job in &self.jobs {
            self.port.forward_interrupt(job.pid);
        }
        while let Some(job) = self.jobs.pop() {
            if self.port.wait_for_interrupted(job.pid)
                && !self.special(b".PRECIOUS", &job.target)
                && !self.special(b".PHONY", &job.target)
            {
                self.port.remove_interrupted(&job.target, job.stamp);
            }
            let _ = self.finish(job, Err(()));
        }
    }

    fn reap(&mut self, pid: i32, success: bool) -> Result<(), ()> {
        let Some(index) = self.jobs.iter().position(|job| job.pid == pid) else { return Ok(()); };
        let mut job = self.jobs.swap_remove(index);
        let result = if success || job.ignore {
            self.advance(&mut job)
        } else {
            self.error(&job.target, b"recipe failed")
        };
        if result == Ok(true) {
            self.jobs.push(job);
            return Ok(());
        }
        let target = job.target.clone();
        let complete = self.finish(job, result.map(|_| ()));
        self.state.insert(target, State::Finished(complete));
        complete.map(|_| ())
    }

    fn simulates_updates(&self) -> bool {
        self.options.question || self.options.dry_run
    }

    fn stat_target(&mut self, target: &[u8]) -> Result<Option<Timestamp>, ()> {
        self.port.modified(target).map_err(|()| self.port.diagnostic(target, b"cannot stat target"))
    }

    fn special(&self, name: &[u8], target: &[u8]) -> bool {
        self.description.rules.get(name).is_some_and(|rule| {
            rule.applies_to_all || rule.prerequisites.iter().any(|entry| entry == target)
        })
    }

    fn error<T>(&mut self, target: &[u8], message: &[u8]) -> Result<T, ()> {
        self.port.diagnostic(target, message);
        Err(())
    }
}

fn strip_continuation_tabs(command: &mut Vec<u8>) {
    if !command.contains(&b'\n') { return; }
    let mut backslash = false;
    let mut after_continuation = false;
    command.retain(|&byte| {
        let skip = after_continuation && byte == b'\t';
        after_continuation = backslash && byte == b'\n';
        backslash = byte == b'\\' && !backslash;
        !skip
    });
}

fn newer_stamp(candidate: Option<Timestamp>, target: Option<Timestamp>, whole_seconds: bool) -> bool {
    if whole_seconds {
        candidate.map(|(seconds, _)| seconds) > target.map(|(seconds, _)| seconds)
    } else {
        candidate > target
    }
}
