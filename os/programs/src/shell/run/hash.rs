//! Explicitly remembered utility paths in the current shell environment.

use core::cell::Ref;
use super::{command, diagnostic, exec::command_path, functions, is_builtin, write_all, Edits, Shell, STORAGE};
use dcpu32_user::PATH_MAX;

const NAME: &[u8] = b"hash";
const LOCATIONS: usize = 16;

struct Location {
    bytes: [u8; PATH_MAX],
    len: usize,
}

impl Location {
    fn path(&self) -> &[u8] {
        &self.bytes[..self.len]
    }

    fn names(&self, name: &[u8]) -> bool {
        self.len != 0 && self.path().rsplit(|&byte| byte == b'/').next() == Some(name)
    }
}

pub(super) struct CommandHash {
    locations: [Location; LOCATIONS],
    revision: u32,
}

impl CommandHash {
    pub(super) const fn new() -> Self {
        Self { locations: [const { Location { bytes: [0; PATH_MAX], len: 0 } }; LOCATIONS], revision: 0 }
    }

    fn clear(&mut self, revision: u32) {
        for location in &mut self.locations {
            location.len = 0;
        }
        self.revision = revision;
    }

    fn remember(&mut self, name: &[u8], path: &[u8]) -> bool {
        let slot = self.locations.iter().position(|location| location.names(name))
            .or_else(|| self.locations.iter().position(|location| location.len == 0));
        let Some(slot) = slot else { return false };
        let location = &mut self.locations[slot];
        location.bytes[..path.len()].copy_from_slice(path);
        location.len = path.len();
        true
    }
}

impl Shell<'_> {
    pub(super) fn remember_external_command(&self, name: &[u8]) {
        if name.contains(&b'/') || command::reserved(name) || is_builtin(name)
            || self.remembered_command(name, None).is_some()
        {
            return;
        }
        let path = command_path(self.variables.view().value(b"PATH"), false);
        // A later chdir can change the result of a search with relative entries.
        if !path.split(|&byte| byte == b':').all(|entry| entry.starts_with(b"/")) {
            return;
        }
        let mut candidate = [0; PATH_MAX];
        if let Some(length) = command::executable(name, path, &mut candidate, command::Lookup::AutomaticHash) {
            let revision = self.variables.path_revision();
            let mut commands = STORAGE.command_hash.borrow_mut();
            if commands.revision != revision {
                commands.clear(revision);
            }
            let _ = commands.remember(name, &candidate[..length]);
        }
    }

    pub(super) fn remembered_command(&self, name: &[u8], temporary: Option<&Edits>) -> Option<Ref<'static, [u8]>> {
        if name.contains(&b'/') || temporary.is_some_and(Edits::overrides_path) {
            return None;
        }
        let commands = STORAGE.command_hash.borrow();
        if commands.revision != self.variables.path_revision() {
            return None;
        }
        Ref::filter_map(commands, |commands| {
            commands.locations.iter().find(|location| location.names(name)).map(Location::path)
        }).ok()
    }

    pub(super) fn hash_builtin<'a>(
        &mut self, args: impl Iterator<Item = &'a [u8]>, temporary: Option<&Edits>,
    ) -> u8 {
        let mut args = args.peekable();
        let reset = args.next_if_eq(&b"-r".as_slice()).is_some();
        let operands_only = !reset && args.next_if_eq(&b"--".as_slice()).is_some();
        if !operands_only && args.peek().is_some_and(|arg| reset || (arg.len() > 1 && arg[0] == b'-')) {
            diagnostic(NAME, b"", b"usage: hash [utility ...] or hash -r");
            return 2;
        }
        let scoped = temporary.is_some_and(Edits::overrides_path);
        let revision = self.variables.path_revision();
        let mut commands = STORAGE.command_hash.borrow_mut();
        if !scoped && (reset || commands.revision != revision) {
            commands.clear(revision);
        }
        if reset {
            return 0;
        }
        if args.peek().is_none() {
            return u8::from(!scoped && commands.locations.iter().filter(|location| location.len != 0)
                .any(|location| write_all(1, location.path()).and_then(|()| write_all(1, b"\n")).is_err()));
        }
        let view = self.variables.view();
        let view = if let Some(edits) = temporary { view.with(edits) } else { view };
        let path = command_path(view.value(b"PATH"), false);
        let mut candidate = [0; PATH_MAX];
        let mut failed = false;
        for name in args {
            if command::reserved(name) || is_builtin(name) || functions::defined(name) {
                continue;
            }
            let result = command::executable(name, path, &mut candidate, command::Lookup::ExplicitHash);
            let error: &[u8] = if let Some(len) = result {
                if scoped || name.contains(&b'/') || commands.remember(name, &candidate[..len]) {
                    continue;
                }
                b"command table full"
            } else {
                b"not found"
            };
            diagnostic(NAME, name, error);
            failed = true;
        }
        u8::from(failed)
    }
}
