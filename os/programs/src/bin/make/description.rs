//! Parse makefile descriptions and expand macros without accessing the guest.
use alloc::{collections::BTreeMap, vec::Vec};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Origin {
    Default,
    Environment,
    File,
    OverrideEnvironment,
    InheritedFlags,
    CommandLine,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Assignment {
    Deferred,
    Immediate,
    DeferredAfterExpansion,
    Append,
    Conditional,
    Shell,
}

#[derive(Default)]
struct Expansion {
    invokes_make: bool,
    keep_double_dollars: bool,
}

struct Macro {
    origin: Origin,
    value: Vec<u8>,
    immediate: bool,
}

#[derive(Default)]
pub(super) struct Rule {
    pub prerequisites: Vec<Vec<u8>>,
    pub recipes: Vec<Vec<u8>>,
}

#[derive(Default)]
pub(super) struct Description {
    macros: BTreeMap<Vec<u8>, Macro>,
    pub rules: BTreeMap<Vec<u8>, Rule>,
    pub first_goal: Option<Vec<u8>>,
    pub precious_all: bool,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Automatic<'a> {
    pub target: &'a [u8],
    pub member: &'a [u8],
    pub first: &'a [u8],
    pub newer: &'a [u8],
    pub prerequisites: &'a [&'a [u8]],
    pub stem: Option<&'a [u8]>,
}

type ParseError = &'static [u8];
pub(super) struct FileError {
    pub path: Vec<u8>,
    pub line: usize,
    pub message: ParseError,
}

pub(super) trait ParsePort {
    fn include(&mut self, current: &Description, path: &[u8], optional: bool) -> Result<Option<Vec<u8>>, ParseError>;
    fn capture(&mut self, current: &Description, command: &[u8], recursive: bool) -> Result<Vec<u8>, ParseError>;
}

impl ParsePort for () {
    fn include(&mut self, _: &Description, _: &[u8], _: bool) -> Result<Option<Vec<u8>>, ParseError> {
        Err(b"unexpected include in built-in rules")
    }

    fn capture(&mut self, _: &Description, _: &[u8], _: bool) -> Result<Vec<u8>, ParseError> {
        Err(b"unexpected shell assignment in built-in rules")
    }
}

#[derive(Default)]
struct PendingRule {
    targets: Vec<Vec<u8>>,
    has_recipe: bool,
}

const INCLUDE_DEPTH: usize = 32;
const EXPANSION_DEPTH: usize = 128;
pub(super) const EXPANSION_BYTES: usize = 1024 * 1024;

impl Description {
    pub fn define(&mut self, name: &[u8], value: &[u8], origin: Origin) {
        self.define_value(name, value, origin, false);
    }

    pub fn define_literal(&mut self, name: &[u8], value: &[u8], origin: Origin) {
        self.define_value(name, value, origin, true);
    }

    fn define_value(&mut self, name: &[u8], value: &[u8], origin: Origin, immediate: bool) {
        if self.macros.get(name).is_some_and(|entry| entry.origin > origin) {
            return;
        }
        self.macros.insert(name.to_vec(), Macro { origin, value: value.to_vec(), immediate });
    }

    pub fn parse(
        &mut self, path: &[u8], input: &[u8],
        port: &mut impl ParsePort,
    ) -> Result<(), FileError> {
        self.parse_file(path, input, &mut PendingRule::default(), &mut alloc::vec![path.to_vec()], port)
    }

    fn parse_file(
        &mut self, path: &[u8], input: &[u8], pending: &mut PendingRule, stack: &mut Vec<Vec<u8>>,
        port: &mut impl ParsePort,
    ) -> Result<(), FileError> {
        let error = |line, message| FileError { path: path.to_vec(), line, message };
        if input.contains(&0) {
            return Err(error(1, b"NUL byte in makefile"));
        }
        let mut lines = input.split_inclusive(|&byte| byte == b'\n').enumerate();
        while let Some((line_number, line)) = lines.next() {
            let fail = |message| error(line_number + 1, message);
            let recipe = line.starts_with(b"\t");
            let mut line = line.strip_suffix(b"\n").unwrap_or(line).to_vec();
            while trailing_escape(&line) {
                let Some((_, next)) = lines.next() else { break; };
                let next = next.strip_suffix(b"\n").unwrap_or(next);
                if recipe {
                    line.push(b'\n');
                    line.extend_from_slice(next.strip_prefix(b"\t").unwrap_or(next));
                } else {
                    line.pop();
                    line.push(b' ');
                    line.extend_from_slice(trim_left(next));
                }
            }

            let result = if recipe && !pending.targets.is_empty() {
                self.add_recipe(&pending.targets, &line[1..], &mut pending.has_recipe)
            } else {
                let parts = strip_comment(&line, assignment(trim(&line)).is_none());
                if let Some((argument, optional)) = include_argument(&parts) {
                    let paths = self.expand(argument, Automatic::default()).map_err(fail)?;
                    for child in words(&paths) {
                        if stack.iter().any(|entry| entry == child) {
                            return Err(fail(b"include cycle"));
                        }
                        if stack.len() > INCLUDE_DEPTH {
                            return Err(fail(b"include nesting exceeds 32 files"));
                        }
                        if let Some(data) = port.include(self, child, optional).map_err(fail)? {
                            stack.push(child.to_vec());
                            let result = self.parse_file(child, &data, pending, stack, port);
                            stack.pop();
                            result?;
                        }
                    }
                    continue;
                }
                let text = trim(&parts);
                if text.is_empty() {
                    continue;
                }
                pending.targets.clear();
                pending.has_recipe = false;
                self.parse_rule(text, &mut pending.targets, &mut pending.has_recipe, port)
            };
            result.map_err(fail)?;
        }
        Ok(())
    }

    fn parse_rule(
        &mut self, line: &[u8], targets: &mut Vec<Vec<u8>>, has_recipe: &mut bool, port: &mut impl ParsePort,
    ) -> Result<(), ParseError> {
        if let Some((name, operator, value)) = assignment(line) {
            let value = trim_left(value);
            if operator == Assignment::Shell {
                let (command, recursive) = self.expand_recipe(value, Automatic::default())?;
                let output = port.capture(self, &command, recursive)?;
                let start = output.iter().position(|&byte| !matches!(byte, b' ' | b'\t'..=b'\r')).unwrap_or(output.len());
                let output = &output[start..];
                let mut value = output.strip_suffix(b"\n").unwrap_or(output).to_vec();
                for byte in &mut value {
                    if *byte == b'\n' { *byte = b' '; }
                }
                self.define(name, &value, Origin::File);
                return Ok(());
            }
            return self.assign(name, operator, value, Origin::File);
        }
        let (header, recipe) = split(line, b';').map_or((line, None), |(header, recipe)| (header, Some(recipe)));
        let expanded = self.expand(header, Automatic::default())?;
        let (names, dependencies) = split(&expanded, b':').ok_or(b"expected a target rule" as ParseError)?;
        if dependencies.starts_with(b":") {
            return Err(b"double-colon rules are unsupported");
        }
        let prerequisites: Vec<_> = words(dependencies).map(<[u8]>::to_vec).collect();
        targets.extend(words(names).map(<[u8]>::to_vec));
        if targets.is_empty() {
            return Err(b"rule has no targets");
        }
        for target in &*targets {
            if self.first_goal.is_none() && (!target.starts_with(b".") || target.contains(&b'/')) {
                self.first_goal = Some(target.clone());
            }
            self.precious_all |= target == b".PRECIOUS" && prerequisites.is_empty();
            let rule = self.rules.entry(target.clone()).or_default();
            if target == b".SUFFIXES" && prerequisites.is_empty() {
                rule.prerequisites.clear();
            } else {
                rule.prerequisites.extend(prerequisites.iter().cloned());
            }
        }
        if let Some(recipe) = recipe {
            self.add_recipe(targets, trim_left(recipe), has_recipe)?;
        }
        Ok(())
    }

    fn add_recipe(&mut self, targets: &[Vec<u8>], recipe: &[u8], has_recipe: &mut bool) -> Result<(), ParseError> {
        for target in targets {
            let inference = self.inference_name(target);
            let rule = self.rules.get_mut(target).expect("parsed target");
            if !*has_recipe && !rule.recipes.is_empty() {
                if !inference {
                    return Err(b"target has more than one recipe");
                }
                rule.recipes.clear();
            }
            rule.recipes.push(recipe.to_vec());
        }
        *has_recipe = true;
        Ok(())
    }

    pub fn assign(&mut self, name: &[u8], operator: Assignment, value: &[u8], origin: Origin) -> Result<(), ParseError> {
        use Assignment::*;
        let old = self.macros.get(name);
        if old.is_some_and(|entry| entry.origin > origin) || (operator == Conditional && old.is_some()) {
            return Ok(());
        }
        let immediate = operator == Immediate || (operator == Append && old.is_some_and(|entry| entry.immediate));
        let value = if operator == DeferredAfterExpansion {
            let mut value_out = Vec::new();
            let mut expansion = Expansion { keep_double_dollars: true, ..Expansion::default() };
            self.expand_into(value, Automatic::default(), 0, &mut value_out, &mut expansion)?;
            value_out
        } else if immediate {
            self.expand(value, Automatic::default())?
        } else {
            value.to_vec()
        };
        let mut destination = if operator == Append {
            self.macros.remove(name).map_or_else(Vec::new, |entry| entry.value)
        } else {
            Vec::new()
        };
        if !destination.is_empty() && !value.is_empty() {
            destination.push(b' ');
        }
        destination.extend_from_slice(&value);
        self.macros.insert(name.to_vec(), Macro { origin, value: destination, immediate });
        Ok(())
    }

    pub fn flag_macros(&self) -> impl Iterator<Item = (&[u8], &[u8], bool)> {
        self.macros.iter()
            .filter(|(name, entry)| entry.origin >= Origin::InheritedFlags
                && !matches!(name.as_slice(), b"MAKEFLAGS" | b"CURDIR"))
            .map(|(name, entry)| (name.as_slice(), entry.value.as_slice(), entry.immediate))
    }

    pub fn command_environment(&self, update_curdir: bool) -> Result<Vec<Vec<u8>>, ParseError> {
        self.macros.iter()
            .filter(|(name, entry)| {
                (update_curdir && name.as_slice() == b"CURDIR")
                    || (entry.origin == Origin::CommandLine && !matches!(name.as_slice(), b"MAKEFLAGS" | b"SHELL"))
            })
            .map(|(name, entry)| {
                let mut value = name.clone();
                value.push(b'=');
                if entry.immediate {
                    append(&mut value, &entry.value)?;
                } else {
                    self.expand_into(&entry.value, Automatic::default(), 0, &mut value, &mut Expansion::default())?;
                }
                Ok(value)
            })
            .collect()
    }

    pub fn expand(&self, input: &[u8], automatic: Automatic<'_>) -> Result<Vec<u8>, ParseError> {
        self.expand_recipe(input, automatic).map(|(output, _)| output)
    }

    pub fn expand_recipe(&self, input: &[u8], automatic: Automatic<'_>) -> Result<(Vec<u8>, bool), ParseError> {
        let mut output = Vec::new();
        let mut expansion = Expansion::default();
        self.expand_into(input, automatic, 0, &mut output, &mut expansion)?;
        Ok((output, expansion.invokes_make))
    }

    fn expand_into(
        &self, mut input: &[u8], automatic: Automatic<'_>, depth: usize,
        output: &mut Vec<u8>, expansion: &mut Expansion,
    ) -> Result<(), ParseError> {
        if depth >= EXPANSION_DEPTH {
            return Err(b"recursive macro expansion");
        }
        while let Some(index) = input.iter().position(|&b| b == b'$') {
            append(output, &input[..index])?;
            input = &input[index + 1..];
            let Some((&first, remaining)) = input.split_first() else { return Err(b"missing macro name after '$'"); };
            if first == b'$' {
                append(output, if expansion.keep_double_dollars { b"$$" } else { b"$" })?;
                input = remaining;
                continue;
            }

            let single = [first];
            let name = match first {
                b'(' | b'{' => {
                    let end = closing_delimiter(remaining, first).ok_or(b"unterminated macro reference" as ParseError)?;
                    input = &remaining[end + 1..];
                    &remaining[..end]
                }
                _ => {
                    input = remaining;
                    &single
                }
            };
            self.expand_reference(name, automatic, depth + 1, output, expansion)?;
        }
        append(output, input)
    }

    fn expand_reference(
        &self, name: &[u8], automatic: Automatic<'_>, depth: usize,
        output: &mut Vec<u8>, expansion: &mut Expansion,
    ) -> Result<(), ParseError> {
        let (name, replacement) = split(name, b':')
            .and_then(|(name, spec)| split(spec, b'=').map(|pair| (name, Some(pair))))
            .unwrap_or((name, None));
        let (symbol, part) = match name {
            [symbol] => (*symbol, 0),
            [symbol, part @ (b'D' | b'F')] => (*symbol, *part),
            _ => (0, 0),
        };
        match symbol {
            b'@' => return append(output, path_part(automatic.target, part)),
            b'%' => return append(output, path_part(automatic.member, part)),
            b'<' => return append(output, path_part(automatic.first, part)),
            b'*' => {
                let name = if automatic.member.is_empty() { automatic.target } else { automatic.member };
                return append(output, path_part(automatic.stem.unwrap_or_else(|| stem(name)), part));
            }
            b'?' if part == 0 => return append(output, automatic.newer),
            b'?' => return append_paths(output, words(automatic.newer), part),
            b'+' => return append_paths(output, automatic.prerequisites.iter().copied(), part),
            b'^' => {
                let distinct = automatic.prerequisites.iter().enumerate()
                    .filter(|(index, path)| !automatic.prerequisites[..*index].contains(path))
                    .map(|(_, path)| *path);
                return append_paths(output, distinct, part);
            }
            _ => (),
        }
        let Some(entry) = self.macros.get(name) else { return Ok(()); };
        expansion.invokes_make |= name == b"MAKE";
        if let Some((before, after)) = replacement {
            let mut value = Vec::new();
            if entry.immediate {
                append(&mut value, &entry.value)?;
            } else {
                self.expand_into(&entry.value, automatic, depth, &mut value, expansion)?;
            }
            let mut words = words(&value).peekable();
            while let Some(word) = words.next() {
                if let Some(base) = word.strip_suffix(before) {
                    append(output, base)?;
                    append(output, after)?;
                } else {
                    append(output, word)?;
                }
                if words.peek().is_some() {
                    append(output, b" ")?;
                }
            }
            Ok(())
        } else if entry.immediate {
            append(output, &entry.value)
        } else {
            self.expand_into(&entry.value, automatic, depth, output, expansion)
        }
    }

    pub fn macros(&self) -> impl Iterator<Item = (&[u8], &[u8])> {
        self.macros.iter().map(|(name, entry)| (name.as_slice(), entry.value.as_slice()))
    }

    pub fn suffixes(&self) -> &[Vec<u8>] {
        self.rules.get(b".SUFFIXES".as_slice()).map_or(&[], |rule| &rule.prerequisites)
    }

    fn inference_name(&self, name: &[u8]) -> bool {
        self.suffixes().iter().any(|prefix| {
            name.strip_prefix(prefix.as_slice())
                .is_some_and(|tail| tail.is_empty() || self.suffixes().iter().any(|suffix| suffix == tail))
        })
    }
}

pub(super) fn archive_member(target: &[u8]) -> Option<(&[u8], &[u8])> {
    let (archive, suffix) = split(target, b'(')?;
    let member = suffix.strip_suffix(b")")?;
    if archive.is_empty() || member.is_empty() || archive.contains(&b')')
        || member.iter().any(|byte| matches!(byte, b'/' | b'(' | b')'))
    {
        return None;
    }
    Some((archive, member))
}

fn path_part(path: &[u8], part: u8) -> &[u8] {
    match part {
        b'D' if !path.is_empty() => directory(path),
        b'F' => basename(path),
        _ => path,
    }
}

fn append_paths<'a>(output: &mut Vec<u8>, paths: impl Iterator<Item = &'a [u8]>, part: u8) -> Result<(), ParseError> {
    let mut paths = paths.peekable();
    while let Some(path) = paths.next() {
        append(output, path_part(path, part))?;
        if paths.peek().is_some() {
            append(output, b" ")?;
        }
    }
    Ok(())
}

fn include_argument(line: &[u8]) -> Option<(&[u8], bool)> {
    let (argument, optional) = line.strip_prefix(b"include").map(|rest| (rest, false))
        .or_else(|| line.strip_prefix(b"-include").map(|rest| (rest, true)))?;
    argument.first().is_some_and(|byte| matches!(byte, b' ' | b'\t')).then_some((argument, optional))
}

pub(super) fn split(bytes: &[u8], at: u8) -> Option<(&[u8], &[u8])> {
    let index = bytes.iter().position(|&byte| byte == at)?;
    Some((&bytes[..index], &bytes[index + 1..]))
}

pub(super) fn command_assignment(operand: &[u8]) -> Option<(&[u8], Assignment, &[u8])> {
    assignment(operand).filter(|(_, operator, _)| matches!(operator,
        Assignment::Deferred | Assignment::Immediate | Assignment::DeferredAfterExpansion))
}

fn assignment(line: &[u8]) -> Option<(&[u8], Assignment, &[u8])> {
    let (left, value) = split(line, b'=')?;
    let (name, operator) = [
        (b":::".as_slice(), Assignment::DeferredAfterExpansion),
        (b"::", Assignment::Immediate),
        (b":", Assignment::Immediate),
        (b"!", Assignment::Shell),
        (b"+", Assignment::Append),
        (b"?", Assignment::Conditional),
    ].into_iter().find_map(|(suffix, operator)| left.strip_suffix(suffix).map(|name| (name, operator)))
        .unwrap_or((left, Assignment::Deferred));
    let name = trim(name);
    (!name.is_empty() && name.iter().all(|&b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-')))
        .then_some((name, operator, value))
}

pub(super) fn words(text: &[u8]) -> impl Iterator<Item = &[u8]> {
    text.split(|&byte| matches!(byte, b' ' | b'\t')).filter(|word| !word.is_empty())
}

fn trim_left(text: &[u8]) -> &[u8] {
    &text[text.iter().position(|&byte| !matches!(byte, b' ' | b'\t')).unwrap_or(text.len())..]
}

fn trim(text: &[u8]) -> &[u8] {
    trim_left(text).trim_ascii_end()
}

fn trailing_escape(line: &[u8]) -> bool {
    line.iter().rev().take_while(|&&byte| byte == b'\\').count() % 2 != 0
}

fn strip_comment(line: &[u8], allow_inline_recipe: bool) -> Vec<u8> {
    let mut result = Vec::new();
    let mut rule = false;
    for (index, &byte) in line.iter().enumerate() {
        rule |= byte == b':';
        if byte == b';' && allow_inline_recipe && rule {
            result.extend_from_slice(&line[index..]);
            break;
        }
        if byte == b'#' {
            if trailing_escape(&result) {
                result.pop();
            } else {
                break;
            }
        }
        result.push(byte);
    }
    result
}

fn closing_delimiter(input: &[u8], open: u8) -> Option<usize> {
    let close = if open == b'(' { b')' } else { b'}' };
    let mut depth = 1;
    for (index, &byte) in input.iter().enumerate() {
        if byte == open {
            depth += 1;
        }
        if byte == close {
            depth -= 1;
            if depth == 0 { return Some(index); }
        }
    }
    None
}

fn append(output: &mut Vec<u8>, bytes: &[u8]) -> Result<(), ParseError> {
    if bytes.len() > EXPANSION_BYTES - output.len() {
        return Err(b"expanded macro value is too long");
    }
    output.extend_from_slice(bytes);
    Ok(())
}

fn basename(name: &[u8]) -> &[u8] {
    name.rsplit(|&byte| byte == b'/').next().unwrap_or(name)
}

fn directory(name: &[u8]) -> &[u8] {
    match name.iter().rposition(|&byte| byte == b'/') {
        Some(0) => &name[..1],
        Some(index) => &name[..index],
        None => b".",
    }
}

fn stem(name: &[u8]) -> &[u8] {
    match basename(name).iter().rposition(|&byte| byte == b'.') {
        Some(index) => &name[..name.len() - basename(name).len() + index],
        None => name,
    }
}
