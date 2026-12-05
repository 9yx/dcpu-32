//! Positional parameter storage and the environment for word expansion.
use super::{syntax::{Error, Here}, variables::{Bindings, View}};
#[cfg(any(target_arch = "dcpu32", test))]
use super::syntax::{MAX_ARGS, MAX_LINE};

#[derive(Clone, Copy)]
pub(super) enum Values<'a> {
    Initial(&'a [&'a [u8]]),
    #[cfg(any(target_arch = "dcpu32", test))]
    Buffered { text: &'a [u8], bounds: &'a [(u16, u16)] },
}

impl<'a> Values<'a> {
    pub(super) fn len(self) -> usize {
        match self {
            Self::Initial(args) => args.len(),
            #[cfg(any(target_arch = "dcpu32", test))]
            Self::Buffered { bounds, .. } => bounds.len(),
        }
    }

    #[cfg(any(target_arch = "dcpu32", test))]
    fn suffix(self, first: usize) -> Self {
        match self {
            Self::Initial(args) => Self::Initial(&args[first..]),
            Self::Buffered { text, bounds } => Self::Buffered { text, bounds: &bounds[first..] },
        }
    }

    pub(super) fn get(self, index: usize) -> Option<&'a [u8]> {
        match self {
            Self::Initial(args) => args.get(index).copied(),
            #[cfg(any(target_arch = "dcpu32", test))]
            Self::Buffered { text, bounds } => {
                let &(start, end) = bounds.get(index)?;
                Some(&text[usize::from(start)..usize::from(end)])
            }
        }
    }
}

type HomeLookup = fn(&[u8], &mut [u8]) -> Result<Option<usize>, Error>;
#[cfg_attr(not(target_arch = "dcpu32"), allow(dead_code))]
pub(super) struct CaptureContext<'a, 'env> {
    pub status: u8,
    pub last_background: Option<i32>,
    pub name: &'a [u8],
    pub pid: u32,
    pub values: Values<'a>,
    pub interactive: bool,
    pub noclobber: bool,
    pub noglob: bool,
    pub pipefail: bool,
    pub errexit: bool,
    pub nounset: bool,
    pub testing_status: bool,
    pub verbose: bool,
    pub xtrace: bool,
    pub variables: &'a mut Bindings<'env>,
    pub command_depth: u8,
    pub source_depth: u8,
    pub function_depth: u8,
    pub evaluating: bool,
    pub execution_depth: u8,
}

pub(super) trait CommandCapture {
    fn run(&mut self, context: CaptureContext<'_, '_>, source: &[u8], output: &mut [u8]) -> Result<(usize, u8), Error>;
}

#[derive(Clone, Copy)]
pub(super) enum UnsetPolicy {
    Ignore,
    Wordexp,
    Shell(Option<fn(&[u8], &[u8])>),
}

impl UnsetPolicy {
    pub(super) fn check(self, name: &[u8]) -> Result<(), Error> {
        match self {
            Self::Ignore => Ok(()),
            Self::Wordexp => Err(Error::BadValue),
            Self::Shell(report) => {
                if let Some(report) = report {
                    report(name, b"parameter is unset");
                }
                // During preview, defer the failure to the executing shell.
                Err(Error::Parameter)
            }
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct WordExpansion {
    pub no_command: bool,
    pub require_defined: bool,
}

#[derive(Clone, Copy)]
pub(super) enum LocaleUse {
    Characters,
    Pattern,
}

pub(super) type LocaleLookup = fn(View<'_>, LocaleUse) -> super::syntax::PatternLocale<'static>;

pub(super) struct Expansion<'a> {
    pub status: u8,
    pub last_background: Option<i32>,
    pub name: &'a [u8],
    pub pid: u32,
    pub values: Values<'a>,
    pub interactive: bool,
    pub noclobber: bool,
    pub noglob: bool,
    pub pipefail: bool,
    pub errexit: bool,
    pub nounset: bool,
    pub testing_status: bool,
    pub allexport: bool,
    pub verbose: bool,
    pub xtrace: bool,
    pub checking: bool,
    pub wordexp: Option<WordExpansion>,
    pub parameter_error: Option<fn(&[u8], &[u8])>,
    pub variables: Bindings<'a>,
    pub locale_lookup: Option<LocaleLookup>,
    pub user_home: Option<HomeLookup>,
    pub capture: Option<&'a mut dyn CommandCapture>,
    pub capture_status: Option<u8>,
    pub here: Option<Here<'a>>,
    pub command_depth: u8,
    pub source_depth: u8,
    pub function_depth: u8,
    pub evaluating: bool,
    pub execution_depth: u8,
}

impl<'a> Expansion<'a> {
    pub(super) const fn new(status: u8, last_background: Option<i32>) -> Self {
        Self {
            status, last_background, name: b"sh", pid: 0,
            values: Values::Initial(&[]), interactive: false, noclobber: false, noglob: false, pipefail: false, errexit: false,
            nounset: false, testing_status: false, allexport: false, verbose: false, xtrace: false,
            checking: false,
            variables: Bindings::Read(View::EMPTY), locale_lookup: None, wordexp: None, parameter_error: None, user_home: None,
            capture: None, capture_status: None, command_depth: 0, source_depth: 0,
            function_depth: 0, evaluating: false, execution_depth: 0, here: None,
        }
    }

    #[cfg(any(target_arch = "dcpu32", test))]
    pub(super) const fn syntax() -> Self {
        Self::syntax_at(0, None)
    }

    pub(super) const fn syntax_at(command_depth: u8, here: Option<Here<'a>>) -> Self {
        Self { values: Values::Initial(&[b"1"]), checking: true, command_depth, here, ..Self::new(0, Some(1)) }
    }

    pub(super) fn capture(&mut self, source: &[u8], output: &mut [u8]) -> Result<(usize, u8), Error> {
        let capture = self.capture.as_deref_mut().ok_or(Error::Parameter)?;
        let context = CaptureContext {
            status: self.status, last_background: self.last_background,
            name: self.name, pid: self.pid, values: self.values,
            interactive: self.interactive, noclobber: self.noclobber, noglob: self.noglob, pipefail: self.pipefail,
            errexit: self.errexit, nounset: self.nounset, testing_status: self.testing_status,
            verbose: self.verbose, xtrace: self.xtrace,
            variables: &mut self.variables, command_depth: self.command_depth, source_depth: self.source_depth,
            function_depth: self.function_depth,
            evaluating: self.evaluating,
            execution_depth: self.execution_depth,
        };
        capture.run(context, source, output)
    }

    pub(super) fn positional(&self, number: usize) -> Option<&'a [u8]> {
        if number == 0 {
            Some(self.name)
        } else if self.checking {
            Some(b"1")
        } else {
            self.values.get(number - 1)
        }
    }

    pub(super) fn pattern_locale(&self) -> super::syntax::PatternLocale<'static> {
        self.locale(LocaleUse::Pattern)
    }

    pub(super) fn character_count(&self, value: &[u8]) -> usize {
        use dcpu32_user::encoding::conversion::LocaleCodeset;

        if value.is_ascii() || !self.locale(LocaleUse::Characters).ctype.is_multibyte() {
            value.len()
        } else {
            LocaleCodeset::UTF8.character_count(value)
        }
    }

    fn locale(&self, purpose: LocaleUse) -> super::syntax::PatternLocale<'static> {
        self.locale_lookup.map_or(super::syntax::PatternLocale::PORTABLE, |lookup| {
            lookup(self.variables.view(), purpose)
        })
    }

    pub(super) fn ifs(&self, split: bool) -> super::ifs::Ifs<'_> {
        let separators = if split { self.variables.view().ifs() } else { &[] };
        super::ifs::Ifs::new(separators, || self.locale(LocaleUse::Characters).ctype.is_multibyte())
    }

    pub(super) fn required_scalar<'b>(
        &'b self, name: &[u8], buffer: &'b mut [u8; 10],
    ) -> Result<Option<&'b [u8]>, Error> {
        let value = self.scalar(name, buffer);
        if value.is_none() {
            self.unset_policy().check(name)?;
        }
        Ok(value)
    }

    pub(super) fn unset_policy(&self) -> UnsetPolicy {
        if self.checking {
            UnsetPolicy::Ignore
        } else if self.nounset {
            UnsetPolicy::Shell(self.parameter_error)
        } else if self.wordexp.is_some_and(|mode| mode.require_defined) {
            UnsetPolicy::Wordexp
        } else {
            UnsetPolicy::Ignore
        }
    }

    pub(super) fn scalar<'b>(&'b self, name: &[u8], buffer: &'b mut [u8; 10]) -> Option<&'b [u8]> {
        let number = match name {
            b"?" => u32::from(self.status),
            b"!" => self.last_background? as u32,
            b"$" => self.pid,
            b"#" => self.values.len() as u32,
            b"-" => {
                let mut used = 0;
                for (enabled, flag) in [
                    (self.allexport, b'a'), (self.noclobber, b'C'), (self.errexit, b'e'),
                    (self.noglob, b'f'), (self.interactive, b'i'), (self.nounset, b'u'),
                    (self.verbose, b'v'), (self.xtrace, b'x'),
                ] {
                    if enabled {
                        buffer[used] = flag;
                        used += 1;
                    }
                }
                return Some(&buffer[..used]);
            }
            digits if digits.iter().all(u8::is_ascii_digit) => {
                let index = digits.iter().fold(0usize, |value, &digit| {
                    value.saturating_mul(10).saturating_add(usize::from(digit - b'0'))
                });
                return self.positional(index);
            }
            _ if self.checking => return Some(b"1"),
            _ => return self.variables.view().value(name),
        };
        Some(decimal(number, buffer))
    }
}

pub(super) fn decimal(mut value: u32, buffer: &mut [u8; 10]) -> &[u8] {
    let mut start = buffer.len();
    loop {
        start -= 1;
        buffer[start] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            return &buffer[start..];
        }
    }
}

#[cfg(any(target_arch = "dcpu32", test))]
pub(super) struct PositionBuffer {
    text: [u8; MAX_LINE],
    bounds: [(u16, u16); MAX_ARGS],
    stored: bool,
    first: usize,
    len: usize,
}

#[cfg(any(target_arch = "dcpu32", test))]
impl PositionBuffer {
    pub(super) const fn new() -> Self {
        Self { text: [0; MAX_LINE], bounds: [(0, 0); MAX_ARGS], stored: false, first: 0, len: 0 }
    }

    pub(super) fn load<'a>(&mut self, args: impl Iterator<Item = &'a [u8]>) -> bool {
        let mut used = 0;
        let mut count = 0;
        for arg in args {
            let end = used + arg.len();
            let Some(output) = self.text.get_mut(used..end) else { return false; };
            let Some(bound) = self.bounds.get_mut(count) else { return false; };
            output.copy_from_slice(arg);
            *bound = (used as u16, end as u16);
            used = end;
            count += 1;
        }
        self.stored = true;
        self.first = 0;
        self.len = count;
        true
    }
}

#[cfg(any(target_arch = "dcpu32", test))]
pub(super) struct Positionals<'a> {
    initial: Values<'a>,
    buffer: PositionBuffer,
}

#[cfg(any(target_arch = "dcpu32", test))]
impl<'a> Positionals<'a> {
    pub(super) fn new(initial: &'a [&'a [u8]]) -> Self {
        Self::inherited(Values::Initial(initial))
    }

    pub(super) fn inherited(initial: Values<'a>) -> Self {
        Self {
            initial, buffer: PositionBuffer { len: initial.len(), ..PositionBuffer::new() },
        }
    }

    pub(super) fn view(&self) -> Values<'_> {
        let buffer = &self.buffer;
        if buffer.stored {
            Values::Buffered { text: &buffer.text, bounds: &buffer.bounds[buffer.first..buffer.len] }
        } else {
            self.initial.suffix(buffer.first)
        }
    }

    pub(super) fn shift(&mut self, count: usize) -> bool {
        if count > self.buffer.len - self.buffer.first {
            return false;
        }
        self.buffer.first += count;
        true
    }

    pub(super) fn replace<'b>(&mut self, args: impl Iterator<Item = &'b [u8]>) -> bool {
        let mut replacement = PositionBuffer::new();
        if !replacement.load(args) {
            return false;
        }
        self.buffer = replacement;
        true
    }

    #[inline(never)]
    pub(super) fn swap_buffer(&mut self, spare: &mut PositionBuffer) {
        core::mem::swap(&mut self.buffer, spare);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn function_parameters_restore_shifted_initial_and_owned_arguments() {
        let mut parameters = Positionals::new(&[b"zero", b"caller"]);
        assert!(parameters.shift(1));
        let mut frame = PositionBuffer::new();
        assert!(frame.load([b"function".as_slice()].into_iter()));
        parameters.swap_buffer(&mut frame);
        assert_eq!(parameters.view().get(0), Some(b"function".as_slice()));
        assert!(parameters.replace([b"new".as_slice()].into_iter()));
        parameters.swap_buffer(&mut frame);
        assert_eq!(parameters.view().get(0), Some(b"caller".as_slice()));

        assert!(parameters.replace([b"owned".as_slice()].into_iter()));
        assert!(frame.load(core::iter::empty()));
        parameters.swap_buffer(&mut frame);
        assert_eq!(parameters.view().len(), 0);
        parameters.swap_buffer(&mut frame);
        assert_eq!(parameters.view().get(0), Some(b"owned".as_slice()));
    }

    #[test]
    fn shifting_and_replacing_leave_zero_and_empty_values_distinct() {
        let mut args = Positionals::new(&[b"one", b"", b"two words"]);
        assert!(args.shift(1));
        assert!(!args.shift(3));
        assert_eq!(args.view().get(0), Some(b"".as_slice()));
        assert_eq!(args.view().get(1), Some(b"two words".as_slice()));
        assert!(args.replace([b"", b"new value".as_slice()].into_iter()));
        assert_eq!(args.view().len(), 2);
        assert!(args.shift(2));
        assert_eq!(args.view().len(), 0);
        assert!(args.replace(core::iter::empty()));
        assert_eq!(args.view().get(0), None);
    }
}
