//! Shell variables backed by the borrowed startup environment and bounded edits.
pub(super) const DEFAULT_IFS: &[u8] = b" \t\n";

pub(super) fn name_byte(byte: u8, first: bool) -> bool {
    byte == b'_' || byte.is_ascii_alphabetic() || (!first && byte.is_ascii_digit())
}

pub(super) fn valid_name(name: &[u8]) -> bool {
    !name.is_empty() && name.iter().enumerate().all(|(n, &byte)| name_byte(byte, n == 0))
}

pub(super) fn split_assignment(word: &[u8]) -> Option<(&[u8], &[u8])> {
    let index = word.iter().position(|&byte| byte == b'=')?;
    let name = &word[..index];
    valid_name(name).then(|| (name, &word[index + 1..]))
}

const BYTES: usize = 2048;
const ENTRIES: usize = 48;
const DEFINED: u8 = 1;
const EXPORTED: u8 = 2;

#[derive(Clone, Copy)]
struct Entry {
    start: u16,
    key_end: u16,
    end: u16,
    flags: u8,
}

#[derive(Clone, Copy)]
struct Variable<'a> {
    encoded: &'a [u8],
    name_len: usize,
    flags: u8,
}

impl<'a> Variable<'a> {
    fn name(self) -> &'a [u8] { &self.encoded[..self.name_len] }

    fn value(self) -> Option<&'a [u8]> {
        (self.flags & DEFINED != 0).then(|| &self.encoded[self.name_len + 1..])
    }

    fn exported(self) -> bool { self.flags & EXPORTED != 0 }
}

pub(super) struct Edits {
    text: [u8; BYTES],
    entries: [Entry; ENTRIES],
    count: usize,
    used: usize,
}

impl Edits {
    pub(super) const fn new() -> Self {
        Self {
            text: [0; BYTES],
            entries: [Entry { start: 0, key_end: 0, end: 0, flags: 0 }; ENTRIES],
            count: 0,
            used: 0,
        }
    }

    fn record(&self, entry: Entry) -> Variable<'_> {
        Variable {
            encoded: &self.text[usize::from(entry.start)..usize::from(entry.end)],
            name_len: usize::from(entry.key_end - entry.start),
            flags: entry.flags,
        }
    }

    fn index(&self, name: &[u8]) -> Option<usize> {
        self.entries[..self.count].iter().position(|&entry| self.record(entry).name() == name)
    }

    fn get(&self, name: &[u8]) -> Option<Variable<'_>> {
        self.index(name).map(|index| self.record(self.entries[index]))
    }

    fn entries(&self) -> impl Iterator<Item = Variable<'_>> + '_ {
        self.entries[..self.count].iter().map(|&entry| self.record(entry))
    }

    #[inline(never)]
    fn available(&self, sizes: &[(&[u8], usize)]) -> bool {
        let mut used = self.used;
        let mut count = self.count;
        for &(name, size) in sizes {
            if let Some(old) = self.get(name) {
                used -= old.encoded.len();
            } else {
                count += 1;
            }
            used += size;
        }
        used <= BYTES && count <= ENTRIES
    }

    #[inline(never)]
    fn remove(&mut self, index: usize) {
        let old = self.entries[index];
        let bytes = old.end - old.start;
        self.text.copy_within(usize::from(old.end)..self.used, usize::from(old.start));
        self.used -= usize::from(bytes);
        self.count -= 1;
        self.entries.copy_within(index + 1..self.count + 1, index);
        for entry in &mut self.entries[index..self.count] {
            entry.start -= bytes;
            entry.key_end -= bytes;
            entry.end -= bytes;
        }
    }

    #[inline(never)]
    pub(super) fn set(&mut self, name: &[u8], value: Option<&[u8]>, export: bool) -> bool {
        let size = name.len() + value.map_or(0, |value| 1 + value.len());
        if !self.available(&[(name, size)]) {
            return false;
        }
        if let Some(index) = self.index(name) {
            self.remove(index);
        }
        let start = self.used;
        let key_end = start + name.len();
        let end = start + size;
        self.text[start..key_end].copy_from_slice(name);
        let mut flags = if export { EXPORTED } else { 0 };
        if let Some(value) = value {
            flags |= DEFINED;
            self.text[key_end] = b'=';
            self.text[key_end + 1..end].copy_from_slice(value);
        }
        self.entries[self.count] = Entry {
            start: start as u16, key_end: key_end as u16, end: end as u16, flags,
        };
        self.count += 1;
        self.used = end;
        true
    }
}

#[derive(Clone, Copy)]
pub(super) struct View<'a> {
    inherited: &'a [&'a [u8]],
    edited: Option<&'a Edits>,
    temporary: Option<&'a Edits>,
}

impl<'a> View<'a> {
    pub(super) const EMPTY: Self = Self { inherited: &[], edited: None, temporary: None };

    pub(super) fn with(self, temporary: &'a Edits) -> Self {
        Self { temporary: Some(temporary), ..self }
    }

    #[inline(never)]
    fn inherited_value(self, name: &[u8]) -> Option<Variable<'a>> {
        self.inherited.iter().find_map(|&encoded| {
            encoded.strip_prefix(name)?.strip_prefix(b"=")?;
            Some(Variable { encoded, name_len: name.len(), flags: DEFINED | EXPORTED })
        })
    }

    fn edit(self, name: &[u8]) -> Option<Variable<'a>> {
        self.temporary.and_then(|edits| edits.get(name))
            .or_else(|| self.edited.and_then(|edits| edits.get(name)))
    }

    #[inline(never)]
    fn get(self, name: &[u8]) -> Option<Variable<'a>> {
        self.edit(name).or_else(|| self.inherited_value(name))
    }

    pub(super) fn value(self, name: &[u8]) -> Option<&'a [u8]> {
        self.get(name).and_then(Variable::value)
    }

    pub(super) fn ifs(self) -> &'a [u8] {
        self.value(b"IFS").unwrap_or(DEFAULT_IFS)
    }

    pub(super) fn exported_names(self) -> impl Iterator<Item = (&'a [u8], Option<&'a [u8]>)> + 'a {
        self.records().filter(|var| var.exported()).map(|var| (var.name(), var.value()))
    }

    pub(super) fn environment(self) -> impl Iterator<Item = &'a [u8]> + 'a {
        self.records().filter(|var| var.exported() && var.value().is_some()).map(|var| var.encoded)
    }

    fn records(self) -> impl Iterator<Item = Variable<'a>> + 'a {
        let inherited = self.inherited.iter().filter_map(move |&encoded| {
            let (name, _) = split_assignment(encoded)?;
            Some(self.edit(name).unwrap_or(Variable {
                encoded, name_len: name.len(), flags: DEFINED | EXPORTED,
            }))
        });
        let edited = self.edited.into_iter().flat_map(Edits::entries).filter(move |var| {
            self.inherited_value(var.name()).is_none()
                && !self.temporary.is_some_and(|edits| edits.get(var.name()).is_some())
        });
        let temporary = self.temporary.into_iter().flat_map(Edits::entries)
            .filter(move |var| self.inherited_value(var.name()).is_none());
        inherited.chain(edited).chain(temporary)
    }
}

pub(super) enum Bindings<'a> {
    Read(View<'a>),
    Write { base: View<'a>, edits: &'a mut Edits },
}

impl Bindings<'_> {
    // Called in the forked child only. Reuse its private writable table,
    // merging lower bindings only when a temporary assignment overlays them.
    #[cfg(any(target_arch = "dcpu32", test))]
    pub(super) fn child(&mut self) -> Option<Variables<'_>> {
        let Self::Write { base, edits } = self else { return None; };
        for variable in base.edited.into_iter().flat_map(Edits::entries) {
            if edits.get(variable.name()).is_none()
                && !edits.set(variable.name(), variable.value(), variable.exported())
            {
                return None;
            }
        }
        Some(Variables { inherited: base.inherited, edited: &mut **edits })
    }

    pub(super) fn view(&self) -> View<'_> {
        match self {
            Self::Read(view) => *view,
            Self::Write { base, edits } => base.with(edits),
        }
    }

    pub(super) fn assign(&mut self, name: &[u8], value: &[u8]) -> bool {
        let exported = self.view().get(name).is_some_and(Variable::exported);
        match self {
            Self::Write { edits, .. } => edits.set(name, Some(value), exported),
            Self::Read(_) => false,
        }
    }
}

pub(super) struct Variables<'a> {
    inherited: &'a [&'a [u8]],
    edited: &'a mut Edits,
}

impl<'a> Variables<'a> {
    pub(super) fn new(inherited: &'a [&'a [u8]], edited: &'a mut Edits) -> Self {
        let mut vars = Self { inherited, edited };
        vars.assign(b"IFS", DEFAULT_IFS, false);
        vars
    }

    pub(super) fn view(&self) -> View<'_> {
        View { inherited: self.inherited, edited: Some(&*self.edited), temporary: None }
    }

    pub(super) fn writable<'b>(&'b mut self, temporary: Option<&'b mut Edits>) -> Bindings<'b> {
        if let Some(edits) = temporary {
            Bindings::Write { base: self.view(), edits }
        } else {
            let base = View { inherited: self.inherited, ..View::EMPTY };
            Bindings::Write { base, edits: &mut *self.edited }
        }
    }

    pub(super) fn assign(&mut self, name: &[u8], value: &[u8], export: bool) -> bool {
        let export = export || self.view().get(name).is_some_and(Variable::exported);
        self.edited.set(name, Some(value), export)
    }

    pub(super) fn mark(&mut self, name: &[u8]) -> bool {
        if let Some(index) = self.edited.index(name) {
            self.edited.entries[index].flags |= EXPORTED;
            return true;
        }
        self.view().get(name).is_some() || self.edited.set(name, None, true)
    }

    pub(super) fn unset(&mut self, name: &[u8]) -> bool {
        if self.inherited.iter().any(|entry| entry.strip_prefix(name).is_some_and(|tail| tail.starts_with(b"="))) {
            self.edited.set(name, None, false)
        } else {
            if let Some(index) = self.edited.index(name) {
                self.edited.remove(index);
            }
            true
        }
    }

    #[cfg(target_arch = "dcpu32")]
    pub(super) fn directory_space(&self, max_path: usize) -> bool {
        self.edited.available(&[(b"PWD", 4 + max_path), (b"OLDPWD", 7 + max_path)])
    }

    #[cfg(target_arch = "dcpu32")]
    pub(super) fn update_directories(&mut self, old: &[u8], current: Option<&[u8]>) {
        let update_current = |this: &mut Self| {
            if let Some(path) = current {
                this.assign(b"PWD", path, false);
            } else {
                this.unset(b"PWD");
            }
        };
        if self.edited.available(&[(b"OLDPWD", 7 + old.len())]) {
            self.assign(b"OLDPWD", old, false);
            update_current(self);
        } else {
            update_current(self);
            self.assign(b"OLDPWD", old, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_preserve_export_and_move_surviving_ranges() {
        let source: &[&[u8]] = &[b"A=one", b"IFS=:"];
        let mut edited = Edits::new();
        let mut vars = Variables::new(source, &mut edited);
        assert_eq!(vars.view().ifs(), DEFAULT_IFS);
        assert!(vars.assign(b"B", b"hidden", false));
        assert!(vars.assign(b"A", b"two", false));
        assert!(vars.assign(b"B", b"", false));
        assert!(vars.mark(b"C"));
        assert!(vars.mark(b"B"));
        assert!(vars.unset(b"A"));
        assert!(!vars.view().exported_names().any(|(name, _)| name == b"A"));
        assert!(vars.view().environment().any(|value| value == b"B="));
        assert!(vars.assign(b"C", b"three", false));
        let mut temporary = Edits::new();
        assert!(temporary.set(b"B", Some(b"temp"), true));
        assert!(vars.view().with(&temporary).environment().any(|entry| entry == b"B=temp"));
        assert_eq!(vars.view().value(b"B"), Some(b"".as_slice()));
        let mut bindings = vars.writable(Some(&mut temporary));
        let mut child = bindings.child().unwrap();
        assert_eq!(child.view().value(b"B"), Some(b"temp".as_slice()));
        assert_eq!(child.view().value(b"A"), None);
        assert!(child.assign(b"B", b"child", false));
        assert!(child.view().environment().any(|entry| entry == b"B=child"));
        assert_eq!(vars.view().value(b"B"), Some(b"".as_slice()));
    }
}
