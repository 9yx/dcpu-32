//! Positional parameter storage and a read-only view for word expansion.
use super::variables::View;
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

#[derive(Clone, Copy)]
pub(super) struct Expansion<'a> {
    pub status: u8,
    pub last_background: Option<i32>,
    pub name: &'a [u8],
    pub pid: u32,
    pub values: Values<'a>,
    pub interactive: bool,
    pub noclobber: bool,
    pub noglob: bool,
    pub checking: bool,
    pub variables: View<'a>,
}

impl<'a> Expansion<'a> {
    pub(super) const fn new(status: u8, last_background: Option<i32>) -> Self {
        Self {
            status, last_background, name: b"sh", pid: 0,
            values: Values::Initial(&[]), interactive: false, noclobber: false, noglob: false, checking: false,
            variables: View::EMPTY,
        }
    }

    pub(super) const fn syntax() -> Self {
        Self { values: Values::Initial(&[b"1"]), checking: true, ..Self::new(0, Some(1)) }
    }

    pub(super) fn positional(self, number: usize) -> Option<&'a [u8]> {
        if number == 0 {
            Some(self.name)
        } else if self.checking {
            Some(b"1")
        } else {
            self.values.get(number - 1)
        }
    }
}

#[cfg(any(target_arch = "dcpu32", test))]
pub(super) struct Positionals<'a> {
    initial: &'a [&'a [u8]],
    text: [u8; MAX_LINE],
    bounds: [(u16, u16); MAX_ARGS],
    stored: bool,
    first: usize,
    len: usize,
}

#[cfg(any(target_arch = "dcpu32", test))]
impl<'a> Positionals<'a> {
    pub(super) fn new(initial: &'a [&'a [u8]]) -> Self {
        Self {
            initial, text: [0; MAX_LINE], bounds: [(0, 0); MAX_ARGS],
            stored: false, first: 0, len: initial.len(),
        }
    }

    pub(super) fn view(&self) -> Values<'_> {
        if self.stored {
            Values::Buffered { text: &self.text, bounds: &self.bounds[self.first..self.len] }
        } else {
            Values::Initial(&self.initial[self.first..])
        }
    }

    pub(super) fn shift(&mut self, count: usize) -> bool {
        if count > self.len - self.first {
            return false;
        }
        self.first += count;
        true
    }

    pub(super) fn replace<'b>(&mut self, args: impl Iterator<Item = &'b [u8]>) -> bool {
        let mut replacement = Self::new(&[]);
        let mut used = 0;
        for arg in args {
            let end = used + arg.len();
            let Some(output) = replacement.text.get_mut(used..end) else { return false; };
            let Some(bound) = replacement.bounds.get_mut(replacement.len) else { return false; };
            output.copy_from_slice(arg);
            *bound = (used as u16, end as u16);
            used = end;
            replacement.len += 1;
        }
        replacement.stored = true;
        *self = replacement;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
