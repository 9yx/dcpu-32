use alloc::{format, rc::Rc, vec::Vec};
use core::ops::Range;
use dcpu32_user::{
    encoding::{case::CaseMapping, conversion::LocaleCodeset},
    ffi::locale_regex_class,
    locale_data::collation::CollationRecord,
    regex::{CaptureRegex, MatchOptions, Syntax},
};

pub(super) type Result<T> = core::result::Result<T, &'static str>;

pub(super) trait Io {
    fn line(&mut self) -> Result<Option<Vec<u8>>>;
    fn output(&mut self, bytes: &[u8]) -> Result<()>;
    fn load(&mut self, path: &[u8]) -> Result<Option<Vec<u8>>>;
    fn save(&mut self, path: &[u8], bytes: &[u8]) -> Result<()>;
    fn recover_input(&mut self) -> bool;
    fn hung_up(&self) -> bool;
    fn interrupted(&self) -> bool;
    fn take_interrupt(&mut self) -> bool;
    fn check_signal(&self) -> Result<()> {
        if self.hung_up() {
            Err("terminal disconnected")
        } else if self.interrupted() {
            Err("interrupted")
        } else {
            Ok(())
        }
    }
    fn save_recovery(&mut self, filename: &[u8], bytes: &[u8]) -> Result<()>;
    fn recovery_error(&mut self, error: &str);
    fn shell(&mut self, command: &[u8], mode: ShellIo<'_>) -> Result<Vec<u8>>;
}

pub(super) enum ShellIo<'a> {
    Inherit,
    Capture,
    Feed(&'a [u8]),
}

#[derive(Clone)]
struct Line {
    id: u64,
    bytes: Rc<[u8]>,
    selected: bool,
}

#[derive(Clone, Default)]
struct Buffer {
    lines: Vec<Line>,
    current: usize,
    marks: [Option<u64>; 26],
    revision: u64,
}

pub(super) struct Editor<'a> {
    buffer: Buffer,
    undo: Option<Buffer>,
    next_id: u64,
    revision: u64,
    saved_revision: u64,
    warned: bool,
    silent: bool,
    prompt: &'a [u8],
    prompting: bool,
    filename: Vec<u8>,
    shell_command: Option<Vec<u8>>,
    pattern: Option<CaptureRegex>,
    codeset: LocaleCodeset,
    case: CaseMapping,
    collation: Option<CollationRecord<'static>>,
    replacement: Option<Vec<Replacement>>,
    error: Option<&'static str>,
    help: bool,
    global: bool,
}

impl<'a> Editor<'a> {
    pub(super) fn new(
        silent: bool, prompt: Option<&'a [u8]>, codeset: LocaleCodeset, case: CaseMapping,
        collation: Option<CollationRecord<'static>>,
    ) -> Self {
        Self {
            buffer: Buffer::default(),
            undo: None,
            next_id: 0,
            revision: 0,
            saved_revision: 0,
            warned: false,
            silent,
            prompt: prompt.unwrap_or(b"*"),
            prompting: prompt.is_some(),
            filename: Vec::new(),
            shell_command: None,
            pattern: None,
            codeset,
            case,
            collation,
            replacement: None,
            error: None,
            help: false,
            global: false,
        }
    }

    pub(super) fn run(mut self, io: &mut impl Io, file: Option<&[u8]>) -> i32 {
        let status = self.command_loop(io, file);
        if io.hung_up() { self.finish_hangup(io) } else { status }
    }

    fn command_loop(&mut self, io: &mut impl Io, file: Option<&[u8]>) -> i32 {
        if let Some(file) = file {
            self.filename = file.to_vec();
            if let Err(message) = self.edit(io, file, true) {
                if io.hung_up() {
                    return 1;
                }
                if !io.interrupted() && (self.report(io, message).is_err() || !io.recover_input()) {
                    return 1;
                }
            }
        }
        while !io.hung_up() {
            if io.take_interrupt() {
                io.recover_input();
                if self.report(io, "interrupted").is_err() && io.check_signal().is_ok() {
                    return 1;
                }
                continue;
            }

            let mut can_recover = false;
            let result = (|| {
                if self.prompting {
                    io.output(self.prompt)?;
                }
                let input = io.line()?;
                can_recover = input.is_some();
                self.command(io, input.as_deref().unwrap_or(b"q"), None)
            })();
            if io.check_signal().is_err() {
                continue;
            }
            match result {
                Ok(true) => return i32::from(self.error.is_some()),
                Ok(false) => {}
                Err(message) => {
                    let reported = self.report(io, message);
                    if io.check_signal().is_err() {
                        continue;
                    }
                    if reported.is_err() || !can_recover || !io.recover_input() {
                        return 1;
                    }
                }
            }
        }
        1
    }

    fn finish_hangup(&self, io: &mut impl Io) -> i32 {
        if !self.buffer.lines.is_empty() && self.buffer.revision != self.saved_revision {
            let result = self.contents(0..self.buffer.lines.len())
                .and_then(|bytes| io.save_recovery(&self.filename, &bytes));
            if let Err(error) = result {
                io.recovery_error(error);
            }
        }
        1
    }

    fn contents(&self, range: Range<usize>) -> Result<Vec<u8>> {
        let lines = &self.buffer.lines[range];
        let size = lines.iter().try_fold(0usize, |size, line| {
            size.checked_add(line.bytes.len())?.checked_add(1)
        }).ok_or("buffer is too large")?;
        let mut data = Vec::new();
        data.try_reserve_exact(size).map_err(|_| "cannot allocate output buffer")?;
        for line in lines {
            data.extend_from_slice(&line.bytes);
            data.push(b'\n');
        }
        Ok(data)
    }

    fn report(&mut self, io: &mut impl Io, message: &'static str) -> Result<()> {
        self.error = Some(message);
        io.output(b"?\n")?;
        if self.help {
            output_line(io, message.as_bytes())?;
        }
        Ok(())
    }

    fn command(
        &mut self,
        io: &mut impl Io,
        mut input: &[u8],
        mut list: Option<&mut core::slice::Iter<'_, Vec<u8>>>,
    ) -> Result<bool> {
        io.check_signal()?;
        let original_current = self.buffer.current;
        let (first, last, count) = self.addresses(&mut input)?;
        let explicit = count > 0;
        let (command, args) = input.split_first().map_or((b'\n', &[][..]), |(&cmd, args)| (cmd, args));
        let current = self.buffer.current;
        let len = self.buffer.lines.len();
        if explicit && matches!(command, b'e' | b'E' | b'f' | b'h' | b'H' | b'P' | b'q' | b'Q' | b'u' | b'!') {
            return Err("unexpected address");
        }
        let global = matches!(command, b'g' | b'G' | b'v' | b'V');
        if self.global && (global
            || (list.is_none() && matches!(command, b'a' | b'c' | b'i'))
            || (list.is_some() && command == b'!'))
        {
            return Err("command is unavailable inside global");
        }
        let whole = global || command == b'w';
        let default = match command {
            b'r' | b'=' => len,
            b'\n' => current + 1,
            _ if whole => len,
            _ => current,
        };
        let end = last.unwrap_or(default);
        let start = if count >= 2 { first.unwrap_or(end) } else if whole && !explicit {
            usize::from(len != 0)
        } else {
            end
        };
        let range = start.saturating_sub(1)..end;
        let valid = || {
            if start == 0 || start > end || end > len {
                Err("invalid line address")
            } else {
                Ok(())
            }
        };
        match command {
            b'a' | b'i' | b'c' => {
                let display = suffix(args)?;
                let replaced = match command {
                    b'c' => { valid()?; range }
                    b'i' => end.saturating_sub(1)..end.saturating_sub(1),
                    _ => end..end,
                };
                if end > len {
                    return Err("invalid line address");
                }
                let mut lines = Vec::new();
                loop {
                    let from_io;
                    let line = match &mut list {
                        Some(lines) => lines.next().map(Vec::as_slice),
                        None => {
                            from_io = io.line()?;
                            from_io.as_deref()
                        }
                    };
                    match line {
                        None | Some(b".") => break,
                        Some(line) => lines.push(self.new_line(line)),
                    }
                }
                io.check_signal()?;
                let after = replaced.start + lines.len();
                if !lines.is_empty() || !replaced.is_empty() {
                    self.changed();
                    self.buffer.lines.splice(replaced, lines);
                }
                self.buffer.current = if command == b'c' && after < self.buffer.lines.len()
                    && after == start - 1
                {
                    after + 1
                } else {
                    after
                };
                self.print_suffix(io, display)?;
            }
            b'd' => {
                valid()?;
                let display = suffix(args)?;
                self.changed();
                self.buffer.lines.drain(range);
                self.buffer.current = start.min(self.buffer.lines.len());
                self.print_suffix(io, display)?;
            }
            b'j' => {
                let display = suffix(args)?;
                let end = if count < 2 { end.saturating_add(1).min(len) } else { end };
                if start == 0 || end < start || end > len {
                    return Err("invalid line address");
                }
                if end > start {
                    let mut joined = Vec::new();
                    for line in &self.buffer.lines[start - 1..end] {
                        joined.extend_from_slice(&line.bytes);
                    }
                    self.changed();
                    let first = &mut self.buffer.lines[start - 1];
                    first.bytes = Rc::from(joined);
                    first.selected = false;
                    self.buffer.lines.drain(start..end);
                }
                self.buffer.current = start;
                self.print_suffix(io, display)?;
            }
            b'm' | b't' => {
                valid()?;
                let mut args = args;
                let destination = self.address(&mut args)?.ok_or("missing destination")?;
                let display = suffix(args)?;
                if destination > len || (command == b'm' && (start..=end).contains(&destination)) {
                    return Err("invalid destination");
                }
                if command == b'm' {
                    self.changed();
                    for line in &mut self.buffer.lines[range.clone()] {
                        line.selected = false;
                    }
                    if destination < start {
                        self.buffer.lines[destination..end].rotate_right(range.len());
                        self.buffer.current = destination + range.len();
                    } else {
                        self.buffer.lines[range.start..destination].rotate_left(range.len());
                        self.buffer.current = destination;
                    }
                } else {
                    let sources = self.buffer.lines[range].to_vec();
                    let copies = sources.into_iter().map(|mut line| {
                        self.next_id += 1;
                        line.id = self.next_id;
                        line.selected = false;
                        line
                    }).collect::<Vec<_>>();
                    let current = destination + copies.len();
                    self.changed();
                    self.buffer.lines.splice(destination..destination, copies);
                    self.buffer.current = current;
                }
                self.print_suffix(io, display)?;
            }
            b'k' => {
                valid()?;
                let (&mark, rest) = args.split_first().ok_or("missing mark")?;
                let slot = mark_index(mark)?;
                let display = suffix(rest)?;
                self.buffer.marks[slot] = Some(self.buffer.lines[end - 1].id);
                self.print_suffix(io, display)?;
            }
            b'p' | b'n' | b'l' | b'\n' => {
                valid()?;
                let display = suffix(args)?.or(Some(if command == b'\n' { b'p' } else { command })).unwrap();
                self.print(io, range, display)?;
            }
            b'=' => {
                if end > len {
                    return Err("invalid line address");
                }
                let display = suffix(args)?;
                number_line(io, end)?;
                self.print_suffix(io, display)?;
            }
            b's' => {
                valid()?;
                self.substitute(io, range, args, list.is_some())?;
            }
            b'g' | b'G' | b'v' | b'V' => {
                if len != 0 || explicit {
                    valid()?;
                }
                return self.global(io, range, args, command, original_current);
            }
            b'!' => {
                self.run_shell(io, args, ShellIo::Inherit)?;
                if !self.silent {
                    io.output(b"!\n")?;
                }
            }
            b'e' | b'E' | b'f' | b'r' | b'w' => {
                let args = trim_start(args);
                let shell = if command == b'f' { None } else { args.strip_prefix(b"!") };
                let file = if args.is_empty() { self.filename.clone() } else { args.to_vec() };
                if shell.is_none() && file.is_empty() {
                    return Err("no current file");
                }
                match command {
                    b'f' => {
                        output_line(io, &file)?;
                        self.filename = file;
                    }
                    b'e' | b'E' => {
                        if let Some(source) = shell {
                            if command == b'e' {
                                self.confirm_discard()?;
                            }
                            let data = self.run_shell(io, source, ShellIo::Capture)?;
                            self.replace_buffer(io, &data)?;
                        } else {
                            self.edit(io, &file, command == b'E')?;
                        }
                    }
                    b'r' => {
                        if end > len {
                            return Err("invalid line address");
                        }
                        let data = match shell {
                            Some(source) => self.run_shell(io, source, ShellIo::Capture)?,
                            None => io.load(&file)?.ok_or("file does not exist")?,
                        };
                        let lines = self.file_lines(&data);
                        io.check_signal()?;
                        if !lines.is_empty() {
                            self.changed();
                            self.buffer.current = end + lines.len();
                            self.buffer.lines.splice(end..end, lines);
                        }
                        if shell.is_none() && self.filename.is_empty() {
                            self.filename = file;
                        }
                        self.count(io, data.len())?;
                    }
                    b'w' => {
                        if !(len == 0 && !explicit) {
                            valid()?;
                        }
                        let data = self.contents(range)?;
                        if let Some(source) = shell {
                            self.run_shell(io, source, ShellIo::Feed(&data))?;
                        } else {
                            io.save(&file, &data)?;
                            io.check_signal()?;
                            if start == usize::from(len != 0) && end == len {
                                self.saved_revision = self.buffer.revision;
                                self.warned = false;
                            }
                            if self.filename.is_empty() {
                                self.filename = file;
                            }
                        }
                        self.count(io, data.len())?;
                    }
                    _ => unreachable!(),
                }
            }
            b'u' => {
                let display = suffix(args)?;
                let undo = self.undo.as_mut().ok_or("nothing to undo")?;
                if self.global {
                    clear_selection(&mut self.buffer);
                }
                core::mem::swap(&mut self.buffer, undo);
                self.warned = false;
                self.print_suffix(io, display)?;
            }
            b'h' | b'H' | b'P' => {
                let display = suffix(args)?;
                match command {
                    b'H' => self.help = !self.help,
                    b'P' => self.prompting = !self.prompting,
                    _ => {}
                }
                if command == b'h' || (command == b'H' && self.help) {
                    if let Some(message) = self.error {
                        output_line(io, message.as_bytes())?;
                    }
                }
                self.print_suffix(io, display)?;
            }
            b'q' | b'Q' => {
                suffix(args)?;
                if command == b'q' {
                    self.confirm_discard()?;
                }
                return Ok(true);
            }
            _ => return Err("unknown command"),
        }
        Ok(false)
    }

    fn addresses(&mut self, input: &mut &[u8]) -> Result<(Option<usize>, Option<usize>, usize)> {
        let mut last = self.address(input)?;
        let mut first = None;
        let mut count = usize::from(last.is_some());
        while let Some((&separator @ (b',' | b';'), rest)) = trim_start(input).split_first() {
            let default = if separator == b';' { self.buffer.current } else { 1 };
            first = Some(last.unwrap_or(default));
            if separator == b';' {
                let line = first.unwrap();
                if line > self.buffer.lines.len() {
                    return Err("invalid line address");
                }
                self.buffer.current = line;
            }
            *input = rest;
            last = self.address(input)?.or(if count == 0 { Some(self.buffer.lines.len()) } else { first });
            count += 2 - usize::from(count > 0);
        }
        *input = trim_start(input);
        Ok((first, last, count))
    }

    fn address(&mut self, input: &mut &[u8]) -> Result<Option<usize>> {
        *input = trim_start(input);
        let Some((&first, rest)) = input.split_first() else { return Ok(None); };
        let mut line = match first {
            b'0'..=b'9' => decimal(input)?.unwrap(),
            b'.' | b'$' => {
                *input = rest;
                if first == b'.' { self.buffer.current } else { self.buffer.lines.len() }
            }
            b'\'' => {
                let (&mark, rest) = rest.split_first().ok_or("missing mark")?;
                *input = rest;
                let id = self.buffer.marks[mark_index(mark)?].ok_or("mark is unset")?;
                self.buffer.lines.iter().position(|line| line.id == id).ok_or("mark is unset")? + 1
            }
            b'/' | b'?' => {
                *input = rest;
                let (pattern, _) = delimited(input, core::slice::from_ref(&first), true);
                self.search(&pattern, first == b'/')?
            }
            b'+' | b'-' => self.buffer.current,
            _ => return Ok(None),
        };
        loop {
            *input = trim_start(input);
            match input.split_first() {
                Some((&sign @ (b'+' | b'-'), rest)) => {
                    *input = trim_start(rest);
                    let count = decimal(input)?.unwrap_or(1);
                    line = if sign == b'+' { line.checked_add(count) } else { line.checked_sub(count) }
                        .ok_or("invalid line address")?;
                }
                Some((b'0'..=b'9', _)) => {
                    line = line.checked_add(decimal(input)?.unwrap()).ok_or("invalid line address")?;
                }
                _ => break,
            }
        }
        if line > self.buffer.lines.len() {
            return Err("invalid line address");
        }
        Ok(Some(line))
    }

    fn set_pattern(&mut self, bytes: &[u8]) -> Result<()> {
        if !bytes.is_empty() {
            self.pattern = Some(CaptureRegex::compile_with_ctype(
                bytes, Syntax::Basic, locale_regex_class, self.collation, self.case, false,
            ).map_err(|_| "invalid regular expression")?);
        }
        self.pattern.as_ref().map(|_| ()).ok_or("no previous regular expression")
    }

    fn search(&mut self, pattern: &[u8], forward: bool) -> Result<usize> {
        self.set_pattern(pattern)?;
        let mut matcher = self.pattern.as_ref().unwrap().matcher().map_err(|_| "cannot prepare regular expression")?;
        let len = self.buffer.lines.len();
        let current = self.buffer.current;
        for offset in 0..len {
            let index = if forward {
                (current + offset) % len
            } else {
                (current.saturating_sub(1) + len - 1 - offset) % len
            };
            if matcher.find_captures_longest(&self.buffer.lines[index].bytes, MatchOptions::default(), &mut [])
                .map_err(|_| "regular expression failed")?
            {
                return Ok(index + 1);
            }
        }
        Err("no match")
    }

    fn substitute(
        &mut self,
        io: &mut impl Io,
        range: Range<usize>,
        mut input: &[u8],
        in_list: bool,
    ) -> Result<()> {
        let &first = input.first().ok_or("missing substitution")?;
        if !valid_delimiter(first) {
            return Err("invalid substitution delimiter");
        }
        let (delimiter, rest) = input.split_at(self.codeset.first_character_width(input));
        input = rest;
        let (pattern, closed) = delimited(&mut input, delimiter, true);
        if !closed {
            return Err("missing replacement");
        }
        let mut tail = input;
        let mut next;
        let mut replacement = Vec::new();
        let closed = loop {
            let segment = tail;
            let (part, closed) = delimited(&mut tail, delimiter, false);
            replacement.extend_from_slice(&part);
            if closed || segment.iter().rev().take_while(|&&byte| byte == b'\\').count() % 2 == 0 {
                break closed;
            }
            if in_list {
                return Err("line splitting is unavailable in a global command list");
            }
            replacement.push(b'\n');
            next = io.line()?.ok_or("incomplete substitution replacement")?;
            tail = &next;
        };
        let mut input = tail;
        let occurrence = decimal(&mut input)?;
        let all = input.first() == Some(&b'g');
        if all {
            input = &input[1..];
        }
        if occurrence == Some(0) || (all && occurrence.is_some()) {
            return Err("invalid occurrence");
        }
        let display = suffix(input)?.or(if closed { None } else { Some(b'p') });
        self.set_pattern(&pattern)?;
        if replacement != b"%" {
            self.replacement = Some(replacement_parts(&replacement));
        }
        let replacement = self.replacement.as_ref().ok_or("no previous replacement")?;
        let splits = replacement.iter().any(|part| matches!(part, Replacement::Byte(b'\n')));
        if in_list && splits {
            return Err("line splitting is unavailable in a global command list");
        }
        let regex = self.pattern.as_ref().unwrap();
        let highest = replacement.iter().filter_map(|part| match part {
            Replacement::Capture(group) => Some(*group),
            Replacement::Byte(_) => None,
        }).max().unwrap_or(0);
        if highest > regex.capture_count() {
            return Err("invalid back-reference");
        }
        let mut matcher = regex.matcher().map_err(|_| "cannot prepare regular expression")?;
        let mut edits = Vec::new();
        for index in range {
            let bytes = &self.buffer.lines[index].bytes;
            let mut captures: [Option<Range<usize>>; 10] = Default::default();
            let (mut search, mut copied, mut matches) = (0, 0, 0);
            let mut nonempty_end = None;
            let mut output = None::<Vec<u8>>;
            while search <= bytes.len() {
                io.check_signal()?;
                let options = MatchOptions { not_beginning_of_line: search != 0, ..Default::default() };
                if !matcher.find_captures_longest(&bytes[search..], options, &mut captures[..=highest])
                    .map_err(|_| "regular expression failed")?
                {
                    break;
                }
                let whole = captures[0].as_ref().unwrap();
                let (start, end) = (search + whole.start, search + whole.end);
                let empty = start == end;
                if !empty || nonempty_end != Some(start) {
                    matches += 1;
                    if matches >= occurrence.unwrap_or(1) {
                        let output = output.get_or_insert_with(Vec::new);
                        output.extend_from_slice(&bytes[copied..start]);
                        for part in replacement {
                            match *part {
                                Replacement::Byte(byte) => output.push(byte),
                                Replacement::Capture(group) => {
                                    if let Some(span) = &captures[group] {
                                        output.extend_from_slice(&bytes[search + span.start..search + span.end]);
                                    }
                                }
                            }
                        }
                        copied = end;
                        if !all { break; }
                    }
                }
                if !empty { nonempty_end = Some(end); }
                search = if empty {
                    end + self.codeset.first_character_width(&bytes[end..]).max(1)
                } else {
                    end
                };
            }
            if let Some(mut output) = output {
                output.extend_from_slice(&bytes[copied..]);
                edits.push((index, output));
            }
        }
        io.check_signal()?;
        if edits.is_empty() {
            return if self.global { Ok(()) } else { Err("no match") };
        }
        self.changed();
        if splits {
            self.apply_split_edits(edits);
        } else {
            for (index, bytes) in edits {
                let line = &mut self.buffer.lines[index];
                line.bytes = Rc::from(bytes);
                line.selected = false;
                self.buffer.current = index + 1;
            }
        }
        self.print_suffix(io, display)
    }

    fn apply_split_edits(&mut self, edits: Vec<(usize, Vec<u8>)>) {
        let added = edits.iter().map(|(_, bytes)| bytes.iter().filter(|&&byte| byte == b'\n').count()).sum::<usize>();
        let mut lines = Vec::with_capacity(self.buffer.lines.len() + added);
        let mut old = core::mem::take(&mut self.buffer.lines).into_iter();
        let mut copied = 0;
        for (index, bytes) in edits {
            lines.extend(old.by_ref().take(index - copied));
            let mut first = old.next().unwrap();
            let mut parts = bytes.split(|&byte| byte == b'\n');
            // Keep the original line identity on the first fragment.
            first.bytes = Rc::from(parts.next().unwrap());
            first.selected = false;
            lines.push(first);
            lines.extend(parts.map(|part| self.new_line(part)));
            self.buffer.current = lines.len();
            copied = index + 1;
        }
        lines.extend(old);
        self.buffer.lines = lines;
    }

    fn global(
        &mut self,
        io: &mut impl Io,
        range: Range<usize>,
        mut input: &[u8],
        command: u8,
        original_current: usize,
    ) -> Result<bool> {
        let interactive = matches!(command, b'G' | b'V');
        let positive = matches!(command, b'g' | b'G');
        let &first = input.first().ok_or("missing regular expression")?;
        if !valid_delimiter(first) {
            return Err("invalid global delimiter");
        }
        let (delimiter, rest) = input.split_at(self.codeset.first_character_width(input));
        input = rest;
        let (pattern, _) = delimited(&mut input, delimiter, true);
        let list = if interactive {
            if !input.trim_ascii().is_empty() {
                return Err("unexpected global command list");
            }
            Vec::new()
        } else {
            command_list(io, input)?
        };
        self.set_pattern(&pattern)?;
        let mut matcher = self.pattern.as_ref().unwrap().matcher().map_err(|_| "cannot prepare regular expression")?;
        let selected = self.buffer.lines[range.clone()].iter().map(|line| {
            io.check_signal()?;
            matcher.find_captures_longest(&line.bytes, MatchOptions::default(), &mut [])
                .map(|matched| matched == positive)
                .map_err(|_| "regular expression failed")
        }).collect::<Result<Vec<_>>>()?;
        let mut before = self.buffer.clone();
        before.current = original_current;
        self.undo = Some(before);
        for (line, selected) in self.buffer.lines[range].iter_mut().zip(selected) {
            line.selected = selected;
        }
        self.global = true;
        let result = self.run_global(io, interactive, &list);
        self.global = false;
        clear_selection(&mut self.buffer);
        if let Some(undo) = &mut self.undo {
            if undo.revision == self.buffer.revision {
                undo.current = self.buffer.current;
            }
        }
        result
    }

    fn run_global(&mut self, io: &mut impl Io, interactive: bool, list: &[Vec<u8>]) -> Result<bool> {
        let mut scan = 0;
        let mut previous = None::<Vec<u8>>;
        while let Some(offset) = self.buffer.lines[scan..].iter().position(|line| line.selected) {
            let index = scan + offset;
            self.buffer.lines[index].selected = false;
            self.buffer.current = index + 1;
            let id = self.buffer.lines[index].id;
            if interactive {
                self.print(io, index..index + 1, b'p')?;
                let input = io.line()?.ok_or("incomplete interactive global command")?;
                match input.trim_ascii() {
                    b"" => {}
                    b"&" => {
                        let command = previous.as_deref().ok_or("no previous global command")?;
                        if self.command(io, command, None)? {
                            return Ok(true);
                        }
                    }
                    _ => {
                        if self.command(io, &input, None)? {
                            return Ok(true);
                        }
                        previous = Some(input);
                    }
                }
            } else {
                let mut lines = list.iter();
                while let Some(command) = lines.next() {
                    if self.command(io, command, Some(&mut lines))? {
                        return Ok(true);
                    }
                }
            }
            // Moved lines are unmarked, so no selection can cross a line
            // that stays at the same index.
            scan = if self.buffer.lines.get(index).is_some_and(|line| line.id == id) {
                index + 1
            } else {
                0
            };
        }
        Ok(false)
    }

    fn new_line(&mut self, bytes: &[u8]) -> Line {
        self.next_id += 1;
        Line { id: self.next_id, bytes: Rc::from(bytes), selected: false }
    }

    fn file_lines(&mut self, data: &[u8]) -> Vec<Line> {
        data.strip_suffix(b"\n").unwrap_or(data)
            .split(|&byte| byte == b'\n')
            .take(if data.is_empty() { 0 } else { usize::MAX })
            .map(|bytes| self.new_line(bytes))
            .collect()
    }

    fn changed(&mut self) {
        if !self.global {
            self.undo = Some(self.buffer.clone());
        }
        self.revision += 1;
        self.buffer.revision = self.revision;
        self.warned = false;
    }

    fn confirm_discard(&mut self) -> Result<()> {
        if self.buffer.revision != self.saved_revision && !self.warned {
            self.warned = true;
            return Err("buffer modified");
        }
        Ok(())
    }

    fn run_shell(&mut self, io: &mut impl Io, mut input: &[u8], mode: ShellIo<'_>) -> Result<Vec<u8>> {
        let mut command = Vec::new();
        let mut expanded = false;
        if let Some(tail) = input.strip_prefix(b"!") {
            command.extend_from_slice(
                self.shell_command.as_deref().ok_or("no previous shell command")?,
            );
            input = tail;
            expanded = true;
        }
        while let Some((&byte, rest)) = input.split_first() {
            input = rest;
            match byte {
                b'%' => {
                    if self.filename.is_empty() {
                        return Err("no current file");
                    }
                    command.extend_from_slice(&self.filename);
                    expanded = true;
                }
                b'\\' if !input.is_empty() => {
                    let escaped = input[0];
                    input = &input[1..];
                    if escaped != b'%' {
                        command.push(byte);
                    }
                    command.push(escaped);
                }
                _ => command.push(byte),
            }
        }
        if expanded {
            output_line(io, &command)?;
        }
        let result = io.shell(&command, mode);
        self.shell_command = Some(command);
        result
    }

    fn edit(&mut self, io: &mut impl Io, file: &[u8], force: bool) -> Result<()> {
        if !force { self.confirm_discard()?; }
        let Some(data) = io.load(file)? else {
            self.filename = file.to_vec();
            return Err("file does not exist");
        };
        io.check_signal()?;
        self.filename = file.to_vec();
        self.replace_buffer(io, &data)
    }

    fn replace_buffer(&mut self, io: &mut impl Io, data: &[u8]) -> Result<()> {
        io.check_signal()?;
        let lines = self.file_lines(data);
        io.check_signal()?;
        self.revision += 1;
        self.buffer = Buffer {
            current: lines.len(),
            lines,
            revision: self.revision,
            ..Default::default()
        };
        if !self.global {
            self.undo = None;
        }
        self.saved_revision = self.buffer.revision;
        self.warned = false;
        self.count(io, data.len())
    }

    fn count(&self, io: &mut impl Io, value: usize) -> Result<()> {
        if !self.silent { number_line(io, value)?; }
        Ok(())
    }

    fn print_suffix(&mut self, io: &mut impl Io, display: Option<u8>) -> Result<()> {
        if let Some(display) = display {
            let current = self.buffer.current;
            if current == 0 { return Err("invalid line address"); }
            self.print(io, current - 1..current, display)?;
        }
        Ok(())
    }

    fn print(&mut self, io: &mut impl Io, range: Range<usize>, display: u8) -> Result<()> {
        for index in range {
            let bytes = &self.buffer.lines[index].bytes;
            if display == b'n' {
                io.output(format!("{}\t", index + 1).as_bytes())?;
            }
            if display == b'l' {
                list(io, bytes)?;
            } else {
                output_line(io, bytes)?;
            }
            self.buffer.current = index + 1;
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum Replacement {
    Byte(u8),
    Capture(usize),
}

fn clear_selection(buffer: &mut Buffer) {
    for line in &mut buffer.lines {
        line.selected = false;
    }
}

fn command_list(io: &mut impl Io, input: &[u8]) -> Result<Vec<Vec<u8>>> {
    let mut list = Vec::new();
    let mut line = if input.is_empty() { b"p".to_vec() } else { input.to_vec() };
    loop {
        if line.last() != Some(&b'\\') {
            list.push(line);
            return Ok(list);
        }
        line.pop();
        list.push(line);
        line = io.line()?.ok_or("incomplete global command list")?;
    }
}

fn replacement_parts(mut input: &[u8]) -> Vec<Replacement> {
    let mut parts = Vec::new();
    while let Some((&byte, rest)) = input.split_first() {
        input = rest;
        parts.push(match byte {
            b'&' => Replacement::Capture(0),
            b'\\' if !input.is_empty() => {
                let escaped = input[0];
                input = &input[1..];
                match escaped {
                    b'1'..=b'9' => Replacement::Capture(usize::from(escaped - b'0')),
                    _ => Replacement::Byte(escaped),
                }
            }
            _ => Replacement::Byte(byte),
        });
    }
    parts
}

fn trim_start(input: &[u8]) -> &[u8] {
    input.trim_ascii_start()
}

fn decimal(input: &mut &[u8]) -> Result<Option<usize>> {
    let mut number = None::<usize>;
    while let Some((&digit @ b'0'..=b'9', rest)) = input.split_first() {
        let value = number.unwrap_or(0).checked_mul(10)
            .and_then(|value| value.checked_add(usize::from(digit - b'0'))).ok_or("number too large")?;
        number = Some(value);
        *input = rest;
    }
    Ok(number)
}

fn delimited(input: &mut &[u8], delimiter: &[u8], regex: bool) -> (Vec<u8>, bool) {
    let mut part = Vec::new();
    let mut bracket_start = None;
    while let Some((&byte, rest)) = input.split_first() {
        if let Some(tail) = input.strip_prefix(delimiter).filter(|_| bracket_start.is_none()) {
            *input = tail;
            return (part, true);
        }
        *input = rest;
        if let Some(start) = bracket_start {
            if byte == b'[' {
                if let Some(&kind @ (b':' | b'.' | b'=')) = rest.first() {
                    if let Some(end) = rest.windows(2).position(|pair| pair == [kind, b']']) {
                        part.push(byte);
                        part.extend_from_slice(&rest[..end + 2]);
                        *input = &rest[end + 2..];
                        continue;
                    }
                }
            }
            if byte == b']' && !matches!(&part[start..], b"[" | b"[^") {
                bracket_start = None;
            }
        } else if regex && byte == b'[' {
            bracket_start = Some(part.len());
        }
        if byte == b'\\' {
            if let Some(tail) = rest.strip_prefix(delimiter) {
                let special = if regex {
                    bracket_start.is_none() && b".[*^$".contains(&delimiter[0])
                } else { b"&%".contains(&delimiter[0]) };
                if delimiter.len() == 1 && special {
                    part.push(byte);
                }
                part.extend_from_slice(delimiter);
                *input = tail;
                continue;
            }
            if let Some((&escaped, tail)) = rest.split_first() {
                part.extend_from_slice(&[byte, escaped]);
                *input = tail;
                continue;
            }
        }
        part.push(byte);
    }
    (part, false)
}

fn valid_delimiter(byte: u8) -> bool {
    !matches!(byte, b'\\' | b' ' | b'\n')
}

fn suffix(input: &[u8]) -> Result<Option<u8>> {
    match input.trim_ascii() {
        [] => Ok(None),
        [byte @ (b'p' | b'n' | b'l')] => Ok(Some(*byte)),
        _ => Err("invalid command suffix"),
    }
}

fn mark_index(mark: u8) -> Result<usize> {
    if mark.is_ascii_lowercase() { Ok(usize::from(mark - b'a')) } else { Err("invalid mark") }
}

fn output_line(io: &mut impl Io, line: &[u8]) -> Result<()> {
    io.output(line)?;
    io.output(b"\n")
}

fn number_line(io: &mut impl Io, value: usize) -> Result<()> {
    io.output(format!("{value}\n").as_bytes())
}

fn list(io: &mut impl Io, bytes: &[u8]) -> Result<()> {
    let mut output = Vec::new();
    let mut column = 0;
    for &byte in bytes {
        let octal = [b'\\', b'0' + (byte >> 6), b'0' + ((byte >> 3) & 7), b'0' + (byte & 7)];
        let repr: &[u8] = match byte {
            b'\\' => b"\\\\",
            7 => b"\\a",
            8 => b"\\b",
            b'\t' => b"\\t",
            11 => b"\\v",
            12 => b"\\f",
            b'\r' => b"\\r",
            b' '..=b'~' => core::slice::from_ref(&byte),
            _ => &octal,
        };
        if column + repr.len() > 71 {
            output.extend_from_slice(b"\\\n");
            column = 0;
        }
        output.extend_from_slice(repr);
        column += repr.len();
    }
    output.extend_from_slice(b"$\n");
    io.output(&output)
}
