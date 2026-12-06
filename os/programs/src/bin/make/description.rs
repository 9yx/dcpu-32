//! Parse makefile descriptions and expand macros without accessing the guest.
use alloc::{borrow::Cow, collections::BTreeMap, vec::Vec};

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
    pub applies_to_all: bool,
}

#[derive(Default)]
pub(super) struct Description {
    macros: BTreeMap<Vec<u8>, Macro>,
    default_sccs_rule: bool,
    pub rules: BTreeMap<Vec<u8>, Rule>,
    pub inference_rules: BTreeMap<Vec<u8>, Rule>,
    pub first_goal: Option<Vec<u8>>,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Automatic<'a> {
    pub target: &'a [u8],
    pub member: &'a [u8],
    pub first: &'a [u8],
    pub newer: &'a [u8],
    pub prerequisites: &'a [&'a [u8]],
    pub inferred_archive_source: Option<&'a [u8]>,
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
    inference: bool,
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

    pub fn parse_defaults(&mut self, input: &[u8]) -> Result<(), FileError> {
        self.parse(b"built-in rules", input, &mut ())?;
        self.default_sccs_rule = self.rules.contains_key(b".SCCS_GET".as_slice());
        Ok(())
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
            let recipe = line.starts_with(b"\t") && !pending.targets.is_empty();
            let mut in_command = recipe;
            let mut line = line.strip_suffix(b"\n").unwrap_or(line).to_vec();
            while trailing_escape(&line) {
                let Some((_, next)) = lines.next() else { break; };
                let next = next.strip_suffix(b"\n").unwrap_or(next);
                in_command |= inline_recipe_start(&line).is_some();
                if in_command {
                    line.push(b'\n');
                    line.extend_from_slice(next);
                } else {
                    line.pop();
                    line.push(b' ');
                    let start = next.iter().position(|&byte| !matches!(byte, b' ' | b'\t'..=b'\r'))
                        .unwrap_or(next.len());
                    line.extend_from_slice(&next[start..]);
                }
            }

            let result = if recipe {
                self.add_recipe(pending, &line[1..])
            } else {
                let parts = strip_comment(&line);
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
                let text = trim_left(&parts);
                if text.is_empty() {
                    continue;
                }
                pending.targets.clear();
                pending.has_recipe = false;
                self.parse_rule(text, pending, port)
            };
            result.map_err(fail)?;
        }
        Ok(())
    }

    fn parse_rule(&mut self, line: &[u8], pending: &mut PendingRule, port: &mut impl ParsePort) -> Result<(), ParseError> {
        if let Some((name, operator, value)) = assignment(line) {
            let name = self.expand_fragment(name, Automatic::default(), 0, &mut Expansion::default())?;
            if !valid_macro_name(&name) {
                return Err(b"invalid macro name");
            }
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
                self.define(&name, &value, Origin::File);
                return Ok(());
            }
            return self.assign(&name, operator, value, Origin::File);
        }
        let (header, recipe) = match syntax_byte(line, None, b';') {
            Some(index) => (&line[..index], Some(&line[index + 1..])),
            None => (line, None),
        };
        let expanded = self.expand(header, Automatic::default())?;
        let (names, dependencies) = split(&expanded, b':').ok_or(b"expected a target rule" as ParseError)?;
        if dependencies.starts_with(b":") {
            return Err(b"double-colon rules are unsupported");
        }
        let prerequisites: Vec<_> = words(dependencies).map(<[u8]>::to_vec).collect();
        pending.targets.extend(words(names).map(<[u8]>::to_vec));
        if pending.targets.is_empty() {
            return Err(b"rule has no targets");
        }
        pending.inference = pending.targets.len() == 1 && prerequisites.is_empty()
            && !special_target(&pending.targets[0]) && self.inference_name(&pending.targets[0]);
        if pending.inference {
            self.inference_rules.insert(pending.targets[0].clone(), Rule::default());
        } else {
            for target in &pending.targets {
                if self.first_goal.is_none() && !special_target(target) {
                    self.first_goal = Some(target.clone());
                }
                if target == b".SCCS_GET" && core::mem::take(&mut self.default_sccs_rule) {
                    self.rules.remove(target);
                }
                let rule = self.rules.entry(target.clone()).or_default();
                if prerequisites.is_empty() && matches!(target.as_slice(), b".IGNORE" | b".SILENT" | b".PRECIOUS") {
                    rule.applies_to_all = true;
                }
                if target == b".SUFFIXES" && prerequisites.is_empty() {
                    rule.prerequisites.clear();
                } else {
                    rule.prerequisites.extend(prerequisites.iter().cloned());
                }
            }
        }
        if let Some(recipe) = recipe {
            self.add_recipe(pending, trim_left(recipe))?;
        }
        Ok(())
    }

    fn add_recipe(&mut self, pending: &mut PendingRule, recipe: &[u8]) -> Result<(), ParseError> {
        let rules = if pending.inference { &mut self.inference_rules } else { &mut self.rules };
        for target in &pending.targets {
            let rule = rules.get_mut(target).expect("parsed target");
            if !pending.has_recipe && !rule.recipes.is_empty() {
                return Err(b"target has more than one recipe");
            }
            rule.recipes.push(recipe.to_vec());
        }
        pending.has_recipe = true;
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
            .filter(|(name, entry)| entry.origin >= Origin::InheritedFlags && name.as_slice() != b"MAKEFLAGS")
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
                    let end = syntax_byte(remaining, Some(first), 0).ok_or(b"unterminated macro reference" as ParseError)?;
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

    fn expand_fragment<'a>(
        &self, source: &'a [u8], automatic: Automatic<'_>, depth: usize, expansion: &mut Expansion,
    ) -> Result<Cow<'a, [u8]>, ParseError> {
        if !source.contains(&b'$') {
            return Ok(Cow::Borrowed(source));
        }
        let mut expanded = Vec::new();
        self.expand_into(source, automatic, depth, &mut expanded, expansion)?;
        Ok(Cow::Owned(expanded))
    }

    fn expand_reference(
        &self, reference: &[u8], automatic: Automatic<'_>, depth: usize,
        output: &mut Vec<u8>, expansion: &mut Expansion,
    ) -> Result<(), ParseError> {
        if let Some(index) = syntax_byte(reference, None, b':') {
            let name = self.expand_fragment(&reference[..index], automatic, depth, expansion)?;
            let right = self.expand_fragment(&reference[index + 1..], automatic, depth, expansion)?;
            let (before, after) = split(&right, b'=').ok_or(b"missing '=' in macro substitution".as_slice())?;
            let mut value = Vec::new();
            self.expand_named(&name, automatic, depth, &mut value, expansion)?;
            substitute(output, &value, before, after)
        } else {
            let name = self.expand_fragment(reference, automatic, depth, expansion)?;
            self.expand_named(&name, automatic, depth, output, expansion)
        }
    }

    fn expand_named(
        &self, name: &[u8], automatic: Automatic<'_>, depth: usize,
        output: &mut Vec<u8>, expansion: &mut Expansion,
    ) -> Result<(), ParseError> {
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
                if let Some(source) = automatic.inferred_archive_source {
                    return append(output, path_part(source, part));
                }
                let distinct = automatic.prerequisites.iter().enumerate()
                    .filter(|(index, path)| !automatic.prerequisites[..*index].contains(path))
                    .map(|(_, path)| *path);
                return append_paths(output, distinct, part);
            }
            _ => (),
        }
        let Some(entry) = self.macros.get(name) else { return Ok(()); };
        expansion.invokes_make |= name == b"MAKE";
        if entry.immediate {
            append(output, &entry.value)
        } else {
            self.expand_into(&entry.value, automatic, depth, output, expansion)
        }
    }

    pub fn macros(&self) -> impl Iterator<Item = (&[u8], &[u8])> {
        self.macros.iter().map(|(name, entry)| (name.as_slice(), entry.value.as_slice()))
    }

    pub fn suffixes(&self) -> impl Iterator<Item = &[u8]> + Clone {
        self.rules.get(b".SUFFIXES".as_slice()).map_or(&[][..], |rule| rule.prerequisites.as_slice())
            .iter().map(Vec::as_slice)
            .filter(|suffix| suffix.strip_prefix(b".").is_some_and(|tail| {
                !tail.is_empty() && !tail.iter().any(|byte| matches!(byte, b'.' | b'/'))
            }))
    }

    fn inference_name(&self, name: &[u8]) -> bool {
        self.suffixes().any(|prefix| {
            name.strip_prefix(prefix)
                .is_some_and(|tail| tail.is_empty() || self.suffixes().any(|suffix| suffix == tail))
        })
    }
}

fn special_target(target: &[u8]) -> bool {
    target.starts_with(b".POSIX") || matches!(target,
        b".DEFAULT" | b".IGNORE" | b".NOTPARALLEL" | b".PHONY" | b".PRECIOUS"
        | b".SCCS_GET" | b".SILENT" | b".SUFFIXES" | b".WAIT")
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
    assignment(operand).filter(|(name, operator, _)| valid_macro_name(name) && matches!(operator,
        Assignment::Deferred | Assignment::Immediate | Assignment::DeferredAfterExpansion))
}

fn assignment(line: &[u8]) -> Option<(&[u8], Assignment, &[u8])> {
    let equal = syntax_byte(line, None, b'=')?;
    let (left, value) = (&line[..equal], &line[equal + 1..]);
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
    macro_name_expression(name).then_some((name, operator, value))
}

fn macro_name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-')
}

fn valid_macro_name(name: &[u8]) -> bool {
    !name.is_empty() && name.iter().copied().all(macro_name_byte)
}

fn macro_name_expression(mut name: &[u8]) -> bool {
    if name.is_empty() { return false; }
    while let Some((&byte, rest)) = name.split_first() {
        name = rest;
        if macro_name_byte(byte) { continue; }
        if byte != b'$' { return false; }
        let Some((&next, rest)) = rest.split_first() else { return false; };
        name = if matches!(next, b'(' | b'{') {
            let Some(end) = syntax_byte(rest, Some(next), 0) else { return false; };
            &rest[end + 1..]
        } else {
            rest
        };
    }
    true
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

fn inline_recipe_start(line: &[u8]) -> Option<usize> {
    let index = syntax_byte(line, None, b';')?;
    let header = &line[..index];
    if include_argument(trim_left(header)).is_some()
        || assignment(header).is_some()
        || !(header.contains(&b':') || header.contains(&b'$'))
    {
        return None;
    }
    let has_comment = header.iter().enumerate()
        .any(|(index, &byte)| byte == b'#' && !trailing_escape(&header[..index]));
    (!has_comment).then_some(index)
}

fn strip_comment(line: &[u8]) -> Vec<u8> {
    let end = inline_recipe_start(line).unwrap_or(line.len());
    let mut result = Vec::new();
    for &byte in &line[..end] {
        if byte == b'#' {
            if trailing_escape(&result) {
                result.pop();
            } else {
                return result;
            }
        }
        result.push(byte);
    }
    result.extend_from_slice(&line[end..]);
    result
}

// Find a separator outside macro references, or the end of one bracketed reference.
fn syntax_byte(input: &[u8], open: Option<u8>, separator: u8) -> Option<usize> {
    let mut brackets = [0; EXPANSION_DEPTH];
    let mut depth = 0;
    if let Some(open) = open {
        brackets[0] = open;
        depth = 1;
    }
    let mut bytes = input.iter().copied().enumerate();
    while let Some((index, byte)) = bytes.next() {
        if depth == 0 && byte == separator {
            return Some(index);
        }
        if byte == b'$' {
            if let Some((_, next @ (b'(' | b'{'))) = bytes.next() {
                *brackets.get_mut(depth)? = next;
                depth += 1;
            }
        } else if depth > 0 {
            let current = brackets[depth - 1];
            if byte == current {
                *brackets.get_mut(depth)? = current;
                depth += 1;
            } else if (current, byte) == (b'(', b')') || (current, byte) == (b'{', b'}') {
                depth -= 1;
                if depth == 0 && open.is_some() {
                    return Some(index);
                }
            }
        }
    }
    None
}

fn substitute(output: &mut Vec<u8>, value: &[u8], before: &[u8], after: &[u8]) -> Result<(), ParseError> {
    let pattern = split(before, b'%');
    let replacement = split(after, b'%');
    let empty = b"".as_slice();
    let words = value.split(|&byte| matches!(byte, b' ' | b'\t' | b'\n')
        || (pattern.is_some() && matches!(byte, b'\x0b'..=b'\r')));
    let mut emitted = false;
    for word in words.filter(|word| !word.is_empty()) {
        let (prefix, middle, suffix) = if let Some((prefix, suffix)) = pattern {
            match word.strip_prefix(prefix).and_then(|base| base.strip_suffix(suffix)) {
                Some(stem) => replacement.map_or((after, empty, empty), |(left, right)| (left, stem, right)),
                None => (word, empty, empty),
            }
        } else {
            word.strip_suffix(before).map_or((word, empty, empty), |base| (base, after, empty))
        };
        if prefix.is_empty() && middle.is_empty() && suffix.is_empty() { continue; }
        if emitted { append(output, b" ")?; }
        append(output, prefix)?;
        append(output, middle)?;
        append(output, suffix)?;
        emitted = true;
    }
    Ok(())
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
