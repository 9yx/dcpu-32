//! Evaluate dependency rules against a file and recipe execution port.
use alloc::{collections::BTreeMap, vec::Vec};

use super::description::{archive_member, Automatic, Description, Rule};

pub(super) type Timestamp = (i64, i32);

pub(super) trait Port {
    fn modified(&mut self, path: &[u8]) -> Result<Option<Timestamp>, ()>;
    fn echo(&mut self, recipe: &[u8]) -> Result<(), ()>;
    fn execute(&mut self, recipe: &[u8], ignore_failure: bool) -> Result<bool, ()>;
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
}

#[derive(Clone, Copy)]
struct ResultStamp {
    stamp: Option<Timestamp>,
    updated: bool,
}

#[derive(Clone, Copy)]
enum State {
    Visiting,
    Finished(Result<ResultStamp, ()>),
}

pub(super) fn run(description: &Description, goals: &[Vec<u8>], options: &Options, port: &mut impl Port) -> i32 {
    let mut build = Build { description, options, port, state: BTreeMap::new() };
    let mut out_of_date = false;
    let mut failed = false;
    for goal in goals {
        match build.visit(goal, 0) {
            Ok(result) => out_of_date |= result.updated,
            Err(()) => {
                failed = true;
                if !options.keep_going { break; }
            }
        }
    }
    if failed { 2 } else { i32::from(options.question && out_of_date) }
}

pub(super) fn remake_include(description: &Description, path: &[u8], invocation: &Options, port: &mut impl Port) -> Result<(), ()> {
    let options = Options { silent: invocation.silent, ignore: invocation.ignore, ..Options::default() };
    let mut build = Build { description, options: &options, port, state: BTreeMap::new() };
    if description.rules.contains_key(path)
        || build.infer(path, false).is_some()
        || (description.rules.contains_key(b".DEFAULT".as_slice()) && build.port.modified(path)? == None)
    {
        build.visit(path, 0)?;
    }
    Ok(())
}

struct Inference<'a> {
    source: Vec<u8>,
    stem: &'a [u8],
    rule: &'a Rule,
}

struct Build<'a, P> {
    description: &'a Description,
    options: &'a Options,
    port: &'a mut P,
    state: BTreeMap<Vec<u8>, State>,
}

impl<'a, P: Port> Build<'a, P> {
    fn visit(&mut self, target: &[u8], depth: usize) -> Result<ResultStamp, ()> {
        match self.state.get(target) {
            Some(State::Finished(result)) => return *result,
            Some(State::Visiting) => return self.error(target, b"dependency cycle"),
            None => (),
        }
        // Keep malformed or generated makefiles from exhausting the guest stack.
        if depth == 128 {
            return self.error(target, b"dependency nesting exceeds 128 targets");
        }
        self.state.insert(target.to_vec(), State::Visiting);
        let result = self.update(target, depth);
        *self.state.get_mut(target).expect("registered target") = State::Finished(result);
        result
    }

    fn update(&mut self, target: &[u8], depth: usize) -> Result<ResultStamp, ()> {
        let archive = archive_member(target);
        if archive.is_none() && target.iter().any(|byte| matches!(byte, b'(' | b')')) {
            return self.error(target, b"invalid archive member target");
        }
        let phony = self.special(b".PHONY", target, false);
        let stamp = if phony { None } else {
            self.port.modified(target).map_err(|()| self.port.diagnostic(target, b"cannot stat target"))?
        };
        let rule = self.description.rules.get(target);
        let inference = if phony || rule.is_some_and(|entry| !entry.recipes.is_empty()) {
            None
        } else {
            self.infer(target, rule.is_some())
        };
        let default = self.description.rules.get(b".DEFAULT".as_slice());
        if rule.is_none() && inference.is_none() && !phony && stamp.is_none() && default.is_none() {
            return self.error(target, b"no rule to make target");
        }
        let ordinary_file = rule.is_none() && !phony && stamp.is_some();
        let fallback = if ordinary_file { None } else { default };
        let recipes = rule.filter(|rule| !rule.recipes.is_empty())
            .or(inference.as_ref().map(|inferred| inferred.rule))
            .or(fallback).map_or(&[][..], |rule| rule.recipes.as_slice());
        let dependencies = rule.map_or(&[][..], |rule| rule.prerequisites.as_slice());
        let implicit = inference.as_ref().map(|inferred| &inferred.source)
            .filter(|source| !dependencies.contains(source));
        let mut newer = Vec::new();
        let mut prerequisites = Vec::new();
        let mut failed = false;
        for prerequisite in dependencies.iter().chain(implicit) {
            // Evaluation is sequential, so a WAIT boundary is already observed.
            if prerequisite == b".WAIT" { continue; }
            prerequisites.push(prerequisite.as_slice());
            match self.visit(prerequisite, depth + 1) {
                Ok(result) if stamp.is_none() || result.updated
                    || newer_stamp(result.stamp, stamp, archive.is_some() || archive_member(prerequisite).is_some()) => {
                    if !newer.is_empty() { newer.push(b' '); }
                    newer.extend_from_slice(prerequisite);
                }
                Ok(_) => (),
                Err(()) => {
                    failed = true;
                    if !self.options.keep_going { break; }
                }
            }
        }
        if failed { return Err(()); }
        if stamp.is_some() && newer.is_empty() {
            return Ok(ResultStamp { stamp, updated: false });
        }
        let (archive_path, member) = archive.unwrap_or((target, b""));
        let automatic = Automatic {
            target: archive_path,
            member,
            first: inference.as_ref().map(|inferred| inferred.source.as_slice())
                .or(prerequisites.first().copied()).unwrap_or(if rule.is_none() { target } else { b"" }),
            newer: &newer,
            prerequisites: &prerequisites,
            stem: inference.as_ref().map(|inferred| inferred.stem),
        };
        if self.options.touch && !phony && !recipes.is_empty() {
            self.port.touch(target, self.options.silent || self.special(b".SILENT", target, true))
                .map_err(|()| self.port.diagnostic(target, b"cannot touch target"))?;
        }
        self.execute(target, recipes, automatic)?;
        Ok(ResultStamp { stamp, updated: true })
    }

    fn infer<'b>(&mut self, target: &'b [u8], explicit: bool) -> Option<Inference<'b>>
    where
        'a: 'b,
    {
        let suffixes = self.description.suffixes();
        let (stem, target_suffix) = if let Some((_, member)) = archive_member(target) {
            let archive = b".a".as_slice();
            if !suffixes.iter().any(|suffix| suffix == archive) { return None; }
            (member.strip_suffix(b".o")?, archive)
        } else {
            let suffix = suffixes.iter().find(|suffix| target.ends_with(suffix));
            let name = target.rsplit(|&byte| byte == b'/').next().unwrap_or(target);
            match suffix {
                Some(suffix) => (&target[..target.len() - suffix.len()], suffix.as_slice()),
                None if !explicit && !name.contains(&b'.') => (target, b"".as_slice()),
                None => return None,
            }
        };
        for source_suffix in suffixes {
            let mut name = source_suffix.clone();
            name.extend_from_slice(target_suffix);
            let Some(rule) = self.description.rules.get(&name).filter(|rule| !rule.recipes.is_empty()) else {
                continue;
            };
            let mut source = stem.to_vec();
            source.extend_from_slice(source_suffix);
            if source != target && self.port.modified(&source).is_ok_and(|stamp| stamp.is_some()) {
                return Some(Inference { source, stem, rule });
            }
        }
        None
    }

    fn execute(&mut self, target: &[u8], recipes: &[Vec<u8>], automatic: Automatic<'_>) -> Result<(), ()> {
        let silent = self.options.silent || self.special(b".SILENT", target, true);
        let ignore = self.options.ignore || self.special(b".IGNORE", target, true);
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
            if (self.options.question || self.options.touch) && !force {
                continue;
            }
            let command = self.description.expand(command, automatic)
                .map_err(|message| self.port.diagnostic(target, message))?;
            if command.trim_ascii().is_empty() { continue; }
            if !silent && (!quiet || self.options.dry_run) {
                self.port.echo(&command).map_err(|()| self.port.diagnostic(target, b"cannot write recipe"))?;
            }
            if (force || !self.options.dry_run) && !self.port.execute(&command, tolerate).unwrap_or(false) {
                if !tolerate {
                    return self.error(target, b"recipe failed");
                }
            }
        }
        Ok(())
    }

    fn special(&self, name: &[u8], target: &[u8], empty_applies: bool) -> bool {
        self.description.rules.get(name).is_some_and(|Rule { prerequisites, .. }| {
            (empty_applies && prerequisites.is_empty()) || prerequisites.iter().any(|entry| entry == target)
        })
    }

    fn error<T>(&mut self, target: &[u8], message: &[u8]) -> Result<T, ()> {
        self.port.diagnostic(target, message);
        Err(())
    }
}

fn newer_stamp(candidate: Option<Timestamp>, target: Option<Timestamp>, whole_seconds: bool) -> bool {
    if whole_seconds {
        candidate.map(|(seconds, _)| seconds) > target.map(|(seconds, _)| seconds)
    } else {
        candidate > target
    }
}
