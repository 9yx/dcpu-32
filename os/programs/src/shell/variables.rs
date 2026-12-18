//! Shell variables backed by the borrowed startup environment and owned edits.
extern crate alloc;

use alloc::vec::Vec;
pub(super) use dcpu32_user::options::Cursor as OptionCursor;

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

const DEFINED: u8 = 1;
const EXPORTED: u8 = 2;
const READONLY: u8 = 4;
const LINENO_UNSET: u8 = 8;
const LINENO: &[u8] = b"LINENO";
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub(super) const LINE_ENTRY_BYTES: usize = b"LINENO=".len() + 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WriteError {
    Readonly,
    Limit,
}

impl WriteError {
    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
    pub(super) fn message(self) -> &'static [u8] {
        match self {
            Self::Readonly => b"readonly variable",
            Self::Limit => b"variable limit exceeded",
        }
    }
}

#[derive(Clone, Copy)]
struct Entry {
    start: usize,
    key_end: usize,
    end: usize,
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
    fn readonly(self) -> bool { self.flags & READONLY != 0 }
}

pub(super) struct Edits {
    text: Vec<u8>,
    entries: Vec<Entry>,
    restore_entries: usize,
    restore_bytes: usize,
    option_cursor: OptionCursor,
    path_revision: u32,
}

impl Edits {
    pub(super) const fn new() -> Self {
        Self {
            text: Vec::new(),
            entries: Vec::new(),
            restore_entries: 0,
            restore_bytes: 0,
            option_cursor: OptionCursor::Next,
            path_revision: 0,
        }
    }

    fn record(&self, entry: Entry) -> Variable<'_> {
        Variable {
            encoded: &self.text[entry.start..entry.end],
            name_len: entry.key_end - entry.start,
            flags: entry.flags,
        }
    }

    fn index(&self, name: &[u8]) -> Option<usize> {
        self.entries.iter().position(|&entry| self.record(entry).name() == name)
    }

    fn get(&self, name: &[u8]) -> Option<Variable<'_>> {
        self.index(name).map(|index| self.record(self.entries[index]))
    }

    fn entries(&self) -> impl Iterator<Item = Variable<'_>> + '_ {
        self.entries.iter().map(|&entry| self.record(entry))
    }

    #[inline(never)]
    fn reserve_writes(&mut self, sizes: &[(&[u8], usize)]) -> Result<(), WriteError> {
        let mut used = self.text.len();
        let mut count = self.entries.len();
        for &(name, size) in sizes {
            if let Some(old) = self.get(name) {
                used -= old.encoded.len();
            } else {
                count += 1;
            }
            used = used.checked_add(size).ok_or(WriteError::Limit)?;
        }
        self.reserve(used, count)
    }

    fn reserve(&mut self, bytes: usize, entries: usize) -> Result<(), WriteError> {
        let bytes = bytes.checked_add(self.restore_bytes).ok_or(WriteError::Limit)?;
        let entries = entries.checked_add(self.restore_entries).ok_or(WriteError::Limit)?;
        self.text.try_reserve(bytes.saturating_sub(self.text.len())).map_err(|_| WriteError::Limit)?;
        self.entries.try_reserve(entries.saturating_sub(self.entries.len())).map_err(|_| WriteError::Limit)
    }

    #[inline(never)]
    fn remove(&mut self, index: usize) {
        let old = self.entries[index];
        if self.record(old).name() == b"PATH" {
            self.path_revision = self.path_revision.wrapping_add(1);
        }
        let bytes = old.end - old.start;
        self.text.copy_within(old.end.., old.start);
        self.text.truncate(self.text.len() - bytes);
        self.entries.remove(index);
        for entry in &mut self.entries[index..] {
            entry.start -= bytes;
            entry.key_end -= bytes;
            entry.end -= bytes;
        }
    }

    #[inline(never)]
    fn store(&mut self, name: &[u8], value: Option<&[u8]>, attributes: u8) -> Result<(), WriteError> {
        let size = name.len() + value.map_or(0, |value| 1 + value.len());
        self.reserve_writes(&[(name, size)])?;
        if let Some(index) = self.index(name) {
            self.remove(index);
        }
        let start = self.text.len();
        let key_end = start + name.len();
        self.text.extend_from_slice(name);
        let mut flags = attributes & !DEFINED;
        if let Some(value) = value {
            flags |= DEFINED;
            self.text.push(b'=');
            self.text.extend_from_slice(value);
        }
        self.entries.push(Entry { start, key_end, end: self.text.len(), flags });
        if name == b"OPTIND" {
            self.option_cursor = OptionCursor::Next;
        }
        if name == b"PATH" {
            self.path_revision = self.path_revision.wrapping_add(1);
        }
        Ok(())
    }

    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
    pub(super) fn overrides_path(&self) -> bool {
        self.get(b"PATH").is_some()
    }
}

#[derive(Clone, Copy)]
pub(super) struct View<'a> {
    inherited: &'a [&'a [u8]],
    edited: Option<&'a Edits>,
    temporary: Option<&'a Edits>,
    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
    line: Option<Variable<'a>>,
}

impl<'a> View<'a> {
    pub(super) const EMPTY: Self = Self { inherited: &[], edited: None, temporary: None,
        #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))] line: None };

    pub(super) fn with(self, temporary: &'a Edits) -> Self {
        Self { temporary: Some(temporary), ..self }
    }

    pub(super) fn tracks_line_number(self) -> bool {
        self.edit(LINENO).is_none_or(|entry| entry.flags & (DEFINED | LINENO_UNSET) == 0)
    }

    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
    pub(super) fn at_line(mut self, number: Option<u32>, storage: &'a mut [u8; LINE_ENTRY_BYTES]) -> Self {
        if let Some(number) = number.filter(|_| self.tracks_line_number()) {
            let mut digits = [0; 10];
            let value = super::parameters::decimal(number, &mut digits);
            let prefix = b"LINENO=";
            storage[..prefix.len()].copy_from_slice(prefix);
            let end = prefix.len() + value.len();
            storage[prefix.len()..end].copy_from_slice(value);
            let flags = self.get(LINENO).map_or(0, |entry| entry.flags) | DEFINED;
            self.line = Some(Variable { encoded: &storage[..end], name_len: LINENO.len(), flags });
        }
        self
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
        #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
        if let Some(line) = self.line.filter(|_| name == LINENO) {
            return Some(line);
        }
        self.edit(name).or_else(|| self.inherited_value(name))
    }

    pub(super) fn value(self, name: &[u8]) -> Option<&'a [u8]> {
        self.get(name).and_then(Variable::value)
    }

    pub(super) fn ifs(self) -> &'a [u8] {
        self.value(b"IFS").unwrap_or(DEFAULT_IFS)
    }

    pub(super) fn is_readonly(self, name: &[u8]) -> bool {
        self.get(name).is_some_and(Variable::readonly)
    }

    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"), test))]
    pub(super) fn option_cursor(self) -> OptionCursor {
        self.temporary.filter(|edits| edits.get(b"OPTIND").is_some()).or(self.edited)
            .map_or(OptionCursor::Next, |edits| edits.option_cursor)
    }

    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"), test))]
    pub(super) fn readonly_names(self) -> impl Iterator<Item = (&'a [u8], Option<&'a [u8]>)> + 'a {
        self.records().filter(|var| var.readonly()).map(|var| (var.name(), var.value()))
    }

    pub(super) fn exported_names(self) -> impl Iterator<Item = (&'a [u8], Option<&'a [u8]>)> + 'a {
        self.records().filter(|var| var.exported()).map(|var| (var.name(), var.value()))
    }

    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
    pub(super) fn defined_names(self) -> impl Iterator<Item = (&'a [u8], &'a [u8])> + 'a {
        self.records().filter_map(|var| Some((var.name(), var.value()?)))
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
        let records = inherited.chain(edited).chain(temporary);
        #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
        let records = records.filter(move |entry| self.line.is_none() || entry.name() != LINENO).chain(self.line);
        records
    }
}

pub(super) enum Bindings<'a> {
    Read(View<'a>),
    Write { base: View<'a>, edits: &'a mut Edits, allexport: bool },
}

impl Bindings<'_> {
    // Called in the forked child only. Reuse its private writable table,
    // merging lower bindings only when a temporary assignment overlays them.
    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"), test))]
    pub(super) fn child(&mut self) -> Option<Variables<'_>> {
        let Self::Write { base, edits, allexport } = self else { return None; };
        let cursor = base.with(edits).option_cursor();
        let overlay_path_revision = base.edited.map(|lower| {
            lower.path_revision.wrapping_add(u32::from(edits.get(b"PATH").is_some()))
        });
        for variable in base.edited.into_iter().flat_map(Edits::entries) {
            if edits.get(variable.name()).is_none()
                && edits.store(variable.name(), variable.value(), variable.flags).is_err()
            {
                return None;
            }
        }
        edits.option_cursor = cursor;
        if let Some(revision) = overlay_path_revision {
            edits.path_revision = revision;
        }
        Some(Variables { inherited: base.inherited, edited: &mut **edits, allexport: *allexport })
    }

    pub(super) fn view(&self) -> View<'_> {
        match self {
            Self::Read(view) => *view,
            Self::Write { base, edits, .. } => base.with(edits),
        }
    }

    pub(super) fn assign(&mut self, name: &[u8], value: &[u8], export: bool) -> Result<(), WriteError> {
        self.write(name, value, if export { EXPORTED } else { 0 })
    }

    fn write(&mut self, name: &[u8], value: &[u8], attributes: u8) -> Result<(), WriteError> {
        let previous = self.view().get(name).map_or(0, |variable| variable.flags);
        if previous & READONLY != 0 {
            return Err(WriteError::Readonly);
        }
        match self {
            Self::Write { edits, allexport, .. } => {
                let exported = if *allexport { EXPORTED } else { 0 };
                edits.store(name, Some(value), previous | attributes | exported)
            }
            Self::Read(_) => Err(WriteError::Limit),
        }
    }
}

pub(super) struct Variables<'a> {
    inherited: &'a [&'a [u8]],
    edited: &'a mut Edits,
    pub(super) allexport: bool,
}

impl<'a> Variables<'a> {
    pub(super) fn new(inherited: &'a [&'a [u8]], edited: &'a mut Edits) -> Self {
        let mut vars = Self { inherited, edited, allexport: false };
        let _ = vars.assign(b"IFS", DEFAULT_IFS, false);
        let _ = vars.assign(b"OPTIND", b"1", false);
        vars
    }

    pub(super) fn view(&self) -> View<'_> {
        View { inherited: self.inherited, edited: Some(&*self.edited), ..View::EMPTY }
    }

    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"), test))]
    pub(super) fn enter_temporary(&mut self, overlay: &Edits, saved: &mut Edits) -> Result<(), WriteError> {
        let edits = &mut *self.edited;
        // Reserve room for both the overlay and the shadowed entries.
        edits.reserve(edits.text.len() + overlay.text.len(), edits.entries.len() + overlay.entries.len())?;
        for variable in overlay.entries() {
            if let Some(old) = edits.get(variable.name()) {
                saved.store(old.name(), old.value(), old.flags)?;
            }
        }
        saved.option_cursor = edits.option_cursor;
        for variable in overlay.entries() {
            if let Some(index) = edits.index(variable.name()) {
                edits.remove(index);
            }
        }
        edits.restore_bytes += saved.text.len();
        edits.restore_entries += saved.entries.len();
        for variable in overlay.entries() {
            edits.store(variable.name(), variable.value(), variable.flags).expect("temporary space checked");
        }
        Ok(())
    }

    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"), test))]
    pub(super) fn leave_temporary(&mut self, overlay: &Edits, saved: &Edits) {
        let edits = &mut *self.edited;
        for variable in overlay.entries() {
            if let Some(index) = edits.index(variable.name()) {
                edits.remove(index);
            }
        }
        edits.restore_bytes -= saved.text.len();
        edits.restore_entries -= saved.entries.len();
        for variable in saved.entries() {
            edits.store(variable.name(), variable.value(), variable.flags).expect("restore space reserved");
        }
        if overlay.get(b"OPTIND").is_some() {
            edits.option_cursor = saved.option_cursor;
        }
    }

    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
    pub(super) fn path_revision(&self) -> u32 {
        self.edited.path_revision
    }

    pub(super) fn writable<'b>(&'b mut self, temporary: Option<&'b mut Edits>) -> Bindings<'b> {
        if let Some(edits) = temporary {
            Bindings::Write { base: self.view(), edits, allexport: self.allexport }
        } else {
            let base = View { inherited: self.inherited, ..View::EMPTY };
            Bindings::Write { base, edits: &mut *self.edited, allexport: self.allexport }
        }
    }

    pub(super) fn assign(&mut self, name: &[u8], value: &[u8], export: bool) -> Result<(), WriteError> {
        self.writable(None).assign(name, value, export)
    }

    pub(super) fn mark(&mut self, name: &[u8]) -> Result<(), WriteError> {
        self.mark_attribute(name, EXPORTED)
    }

    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"), test))]
    pub(super) fn make_readonly(&mut self, name: &[u8], value: Option<&[u8]>) -> Result<(), WriteError> {
        if let Some(value) = value {
            self.writable(None).write(name, value, READONLY)
        } else {
            self.mark_attribute(name, READONLY)
        }
    }

    fn mark_attribute(&mut self, name: &[u8], attribute: u8) -> Result<(), WriteError> {
        if let Some(index) = self.edited.index(name) {
            self.edited.entries[index].flags |= attribute;
            return Ok(());
        }
        let inherited = (View { inherited: self.inherited, ..View::EMPTY }).inherited_value(name);
        if name == LINENO {
            let flags = inherited.map_or(0, |variable| variable.flags);
            return self.edited.store(name, None, flags | attribute);
        }
        if let Some(variable) = inherited {
            if variable.flags & attribute != 0 {
                return Ok(());
            }
            return self.edited.store(name, variable.value(), variable.flags | attribute);
        }
        self.edited.store(name, None, attribute)
    }

    pub(super) fn unset(&mut self, name: &[u8]) -> Result<(), WriteError> {
        if self.view().is_readonly(name) {
            return Err(WriteError::Readonly);
        }
        if name == LINENO {
            return self.edited.store(name, None, LINENO_UNSET);
        }
        if self.inherited.iter().any(|entry| entry.strip_prefix(name).is_some_and(|tail| tail.starts_with(b"="))) {
            self.edited.store(name, None, 0)
        } else {
            if let Some(index) = self.edited.index(name) {
                self.edited.remove(index);
                if name == b"OPTIND" {
                    self.edited.option_cursor = OptionCursor::Next;
                }
            }
            Ok(())
        }
    }

    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"), test))]
    pub(super) fn set_options<'b>(
        &mut self, name: &'b [u8], option: &[u8], argument: Option<&[u8]>, index: &[u8], cursor: OptionCursor,
    ) -> Result<(), (&'b [u8], WriteError)> {
        let mut writes = [(b"OPTIND".as_slice(), Some(index)), (b"OPTARG", argument), (name, Some(option))];
        // An output variable with the same name as a control variable is
        // written last, without reserving space for the same name twice.
        let count = match name {
            b"OPTIND" => {
                writes[0].1 = Some(option);
                2
            }
            b"OPTARG" => {
                writes[1].1 = Some(option);
                2
            }
            _ => 3,
        };
        let view = self.view();
        let mut flags = [0; 3];
        let mut sizes = [(b"".as_slice(), 0); 3];
        for (i, &(name, value)) in writes[..count].iter().enumerate() {
            if view.is_readonly(name) {
                return Err((name, WriteError::Readonly));
            }
            if value.is_some() && (self.allexport || view.get(name).is_some_and(Variable::exported)) {
                flags[i] = EXPORTED;
            }
            sizes[i] = (name, name.len() + value.map_or(0, |value| 1 + value.len()));
        }
        self.edited.reserve_writes(&sizes[..count]).map_err(|error| (name, error))?;
        // Clear the old entries first so shrinking writes release their space.
        for &(name, _) in &writes[..count] {
            if let Some(i) = self.edited.index(name) {
                self.edited.remove(i);
            }
        }
        for (i, &(name, value)) in writes[..count].iter().enumerate() {
            self.edited.store(name, value, flags[i]).map_err(|error| (name, error))?;
        }
        if writes[0].0 != name {
            self.edited.option_cursor = cursor;
        }
        Ok(())
    }

    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
    pub(super) fn reserve_directory_space(&mut self, old: usize, current: usize) -> bool {
        let edits = &mut *self.edited;
        edits.reserve(edits.text.len() + 11 + old + current, edits.entries.len() + 2).is_ok()
    }

    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
    pub(super) fn update_directories(&mut self, old: &[u8], current: Option<&[u8]>) {
        let _ = self.assign(b"OLDPWD", old, false);
        if let Some(path) = current {
            let _ = self.assign(b"PWD", path, false);
        } else {
            let _ = self.unset(b"PWD");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temporary_script_assignments_restore_without_allocating_after_growth() {
        let mut edits = Edits::new();
        let mut variables = Variables::new(&[], &mut edits);
        let outer = alloc::vec![b'x'; 65_536];
        variables.assign(b"VALUE", &outer, false).unwrap();
        variables.edited.option_cursor = OptionCursor::Within(2);
        let mut overlay = Edits::new();
        overlay.store(b"VALUE", Some(b"inner"), EXPORTED).unwrap();
        overlay.store(b"OPTIND", Some(b"2"), EXPORTED).unwrap();
        let mut saved = Edits::new();
        variables.enter_temporary(&overlay, &mut saved).unwrap();
        assert_eq!(variables.view().option_cursor(), OptionCursor::Next);
        assert!(variables.view().environment().any(|entry| entry == b"VALUE=inner"));

        variables.unset(b"VALUE").unwrap();
        for index in 0..50 {
            let name = alloc::format!("FILL_{index}");
            variables.assign(name.as_bytes(), &outer[..2048], false).unwrap();
        }
        let capacities = (variables.edited.text.capacity(), variables.edited.entries.capacity());
        variables.leave_temporary(&overlay, &saved);
        assert_eq!((variables.edited.text.capacity(), variables.edited.entries.capacity()), capacities);
        assert_eq!(variables.view().value(b"VALUE"), Some(outer.as_slice()));
        assert_eq!(variables.view().value(b"FILL_49"), Some(&outer[..2048]));
        assert_eq!(variables.view().value(b"OPTIND"), Some(b"1".as_slice()));
        assert_eq!(variables.view().option_cursor(), OptionCursor::Within(2));
    }

    #[test]
    fn optind_assignment_resets_a_cluster_and_option_writes_are_atomic() {
        let mut edited = Edits::new();
        let mut vars = Variables::new(&[], &mut edited);
        vars.set_options(b"OPT", b"a", Some(b"old"), b"1", OptionCursor::Within(2)).unwrap();
        let mut temporary = Edits::new();
        let mut bindings = vars.writable(Some(&mut temporary));
        assert_eq!(bindings.child().unwrap().view().option_cursor(), OptionCursor::Within(2));
        vars.assign(b"OPTIND", b"1", false).unwrap();
        assert_eq!(vars.view().option_cursor(), OptionCursor::Next);
        vars.make_readonly(b"OPT", None).unwrap();
        assert_eq!(vars.set_options(b"OPT", b"b", None, b"2", OptionCursor::Next),
            Err((b"OPT".as_slice(), WriteError::Readonly)));
        assert_eq!(vars.view().value(b"OPTIND"), Some(b"1".as_slice()));
        assert_eq!(vars.view().value(b"OPTARG"), Some(b"old".as_slice()));
    }

    #[test]
    fn readonly_survives_export_temporary_bindings_and_child_merge() {
        let mut edited = Edits::new();
        let mut vars = Variables::new(&[b"INHERITED=old"], &mut edited);
        vars.make_readonly(b"INHERITED", None).unwrap();
        vars.make_readonly(b"LOCAL", Some(b"fixed")).unwrap();
        vars.make_readonly(b"UNSET", None).unwrap();
        vars.mark(b"LOCAL").unwrap();
        vars.mark(b"UNSET").unwrap();
        assert_eq!(vars.assign(b"UNSET", b"value", false), Err(WriteError::Readonly));
        assert_eq!(vars.unset(b"LOCAL"), Err(WriteError::Readonly));
        assert_eq!(vars.view().readonly_names().count(), 3);
        assert!(vars.view().environment().any(|entry| entry == b"INHERITED=old"));
        assert!(vars.view().environment().any(|entry| entry == b"LOCAL=fixed"));
        assert!(!vars.view().environment().any(|entry| entry.starts_with(b"UNSET=")));

        let mut temporary = Edits::new();
        let mut bindings = vars.writable(Some(&mut temporary));
        assert_eq!(bindings.assign(b"LOCAL", b"shadowed", true), Err(WriteError::Readonly));
        let mut child = bindings.child().unwrap();
        assert_eq!(child.assign(b"INHERITED", b"child", false), Err(WriteError::Readonly));
        assert_eq!(child.view().value(b"LOCAL"), Some(b"fixed".as_slice()));
        assert_eq!(child.view().value(b"UNSET"), None);
    }

    #[test]
    fn edits_preserve_export_and_move_surviving_ranges() {
        let source: &[&[u8]] = &[b"A=one", b"IFS=:"];
        let mut edited = Edits::new();
        let mut vars = Variables::new(source, &mut edited);
        assert_eq!(vars.view().ifs(), DEFAULT_IFS);
        assert!(vars.assign(b"B", b"hidden", false).is_ok());
        assert!(vars.assign(b"A", b"two", false).is_ok());
        assert!(vars.assign(b"B", b"", false).is_ok());
        assert!(vars.mark(b"C").is_ok());
        assert!(vars.mark(b"B").is_ok());
        assert!(vars.unset(b"A").is_ok());
        assert!(!vars.view().exported_names().any(|(name, _)| name == b"A"));
        assert!(vars.view().environment().any(|value| value == b"B="));
        assert!(vars.assign(b"C", b"three", false).is_ok());
        let mut temporary = Edits::new();
        assert!(temporary.store(b"B", Some(b"temp"), EXPORTED).is_ok());
        assert!(vars.view().with(&temporary).environment().any(|entry| entry == b"B=temp"));
        assert_eq!(vars.view().value(b"B"), Some(b"".as_slice()));
        let mut bindings = vars.writable(Some(&mut temporary));
        let mut child = bindings.child().unwrap();
        assert_eq!(child.view().value(b"B"), Some(b"temp".as_slice()));
        assert_eq!(child.view().value(b"A"), None);
        assert!(child.assign(b"B", b"child", false).is_ok());
        assert!(child.view().environment().any(|entry| entry == b"B=child"));
        assert_eq!(vars.view().value(b"B"), Some(b"".as_slice()));
    }
}
