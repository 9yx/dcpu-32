//! Atom identity, table ownership and reference counts within one PM session.

use crate::{EINVAL, ENOENT, ENOSPC, EOVERFLOW};

pub(crate) const SYSTEM_TABLE: u32 = 1;
pub(crate) const NAME_BYTES: usize = 255;
const FIRST_STRING_ATOM: u16 = 0xc000;
const TABLES: usize = 32;
const ENTRIES: usize = 256;

#[derive(Clone, Copy)]
struct Table {
    handle: u32,
    owner: u32,
    next_atom: u16,
}

struct Entry {
    table: u32,
    id: u16,
    usage: u16,
    len: u8,
    name: [u8; NAME_BYTES],
}

pub(crate) struct SessionAtoms {
    tables: [Option<Table>; TABLES],
    entries: [Option<Entry>; ENTRIES],
    next_table: u32,
}

impl SessionAtoms {
    pub(crate) const fn new() -> Self {
        let mut tables = [None; TABLES];
        tables[0] = Some(Table { handle: SYSTEM_TABLE, owner: 0, next_atom: FIRST_STRING_ATOM });
        Self { tables, entries: [const { None }; ENTRIES], next_table: SYSTEM_TABLE + 1 }
    }

    fn table_index(&self, process: u32, table: u32) -> Result<usize, u32> {
        self.tables.iter().position(|slot| {
            slot.is_some_and(|entry| entry.handle == table && (entry.owner == process || table == SYSTEM_TABLE))
        }).ok_or(ENOENT)
    }

    pub(crate) fn create(&mut self, process: u32) -> Result<u32, u32> {
        let free = self.tables.iter_mut().find(|table| table.is_none()).ok_or(ENOSPC)?;
        let handle = self.next_table;
        self.next_table = handle.checked_add(1).ok_or(ENOSPC)?;
        *free = Some(Table { handle, owner: process, next_atom: FIRST_STRING_ATOM });
        Ok(handle)
    }

    pub(crate) fn destroy(&mut self, process: u32, table: u32) -> Result<(), u32> {
        let index = self.table_index(process, table)?;
        if table == SYSTEM_TABLE {
            self.tables[index].as_mut().unwrap().next_atom = FIRST_STRING_ATOM;
        } else {
            self.tables[index] = None;
        }
        self.remove_entries(table);
        Ok(())
    }

    fn remove_entries(&mut self, table: u32) {
        for entry in &mut self.entries {
            if entry.as_ref().is_some_and(|entry| entry.table == table) {
                *entry = None;
            }
        }
    }

    pub(crate) fn reset_process(&mut self, process: u32) {
        for index in 1..self.tables.len() {
            if let Some(table) = self.tables[index].filter(|table| table.owner == process) {
                self.tables[index] = None;
                self.remove_entries(table.handle);
            }
        }
    }

    fn index(&self, table: u32, id: u16) -> Result<usize, u32> {
        self.entries.iter().position(|slot| {
            slot.as_ref().is_some_and(|entry| entry.table == table && entry.id == id)
        }).ok_or(ENOENT)
    }

    fn integer(id: u16) -> bool {
        (1..FIRST_STRING_ATOM).contains(&id)
    }

    pub(crate) fn resolve_id(&mut self, process: u32, table: u32, id: u16, add: bool) -> Result<u16, u32> {
        self.table_index(process, table)?;
        if !Self::integer(id) {
            let index = self.index(table, id)?;
            if add {
                let entry = self.entries[index].as_mut().unwrap();
                entry.usage = entry.usage.checked_add(1).ok_or(EOVERFLOW)?;
            }
        }
        Ok(id)
    }

    pub(crate) fn resolve_name(
        &mut self, process: u32, table: u32, name: &[u8], add: bool,
    ) -> Result<u16, u32> {
        let table_index = self.table_index(process, table)?;
        if name.is_empty() || name.len() > NAME_BYTES || name.contains(&0) { return Err(EINVAL); }
        if let Some(entry) = self.entries.iter_mut().flatten().find(|entry| {
            entry.table == table && &entry.name[..usize::from(entry.len)] == name
        }) {
            if add {
                entry.usage = entry.usage.checked_add(1).ok_or(EOVERFLOW)?;
            }
            return Ok(entry.id);
        }
        if !add { return Err(ENOENT); }

        let slot = self.entries.iter().position(Option::is_none).ok_or(ENOSPC)?;
        let next = |id: u16| id.checked_add(1).unwrap_or(FIRST_STRING_ATOM);
        let mut id = self.tables[table_index].unwrap().next_atom;
        while self.index(table, id).is_ok() {
            id = next(id);
        }
        self.tables[table_index].as_mut().unwrap().next_atom = next(id);
        let mut bytes = [0; NAME_BYTES];
        bytes[..name.len()].copy_from_slice(name);
        self.entries[slot] = Some(Entry { table, id, usage: 1, len: name.len() as u8, name: bytes });
        Ok(id)
    }

    pub(crate) fn delete(&mut self, process: u32, table: u32, id: u16) -> Result<(), u32> {
        let table_index = self.table_index(process, table)?;
        if Self::integer(id) { return Ok(()); }
        let index = self.index(table, id)?;
        let entry = self.entries[index].as_mut().unwrap();
        entry.usage -= 1;
        if entry.usage == 0 {
            self.entries[index] = None;
            self.tables[table_index].as_mut().unwrap().next_atom = id;
        }
        Ok(())
    }

    pub(crate) fn usage(&self, process: u32, table: u32, id: u16) -> Result<u16, u32> {
        self.table_index(process, table)?;
        if Self::integer(id) { return Ok(u16::MAX); }
        Ok(self.entries[self.index(table, id)?].as_ref().unwrap().usage)
    }

    pub(crate) fn length(&self, process: u32, table: u32, id: u16) -> Result<u16, u32> {
        self.table_index(process, table)?;
        if Self::integer(id) { return Ok(6); }
        Ok(u16::from(self.entries[self.index(table, id)?].as_ref().unwrap().len))
    }

    pub(crate) fn name(&self, process: u32, table: u32, id: u16) -> Result<[u8; NAME_BYTES + 1], u32> {
        self.table_index(process, table)?;
        let mut name = [0; NAME_BYTES + 1];
        if Self::integer(id) {
            let mut digits = [0; 5];
            let mut value = id;
            let mut start = digits.len();
            while value != 0 {
                start -= 1;
                digits[start] = b'0' + (value % 10) as u8;
                value /= 10;
            }
            name[0] = b'#';
            name[1..1 + digits.len() - start].copy_from_slice(&digits[start..]);
        } else {
            let entry = self.entries[self.index(table, id)?].as_ref().unwrap();
            name[..usize::from(entry.len)].copy_from_slice(&entry.name[..usize::from(entry.len)]);
        }
        Ok(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_isolate_processes_and_remember_case_and_reference_counts() {
        let mut atoms = SessionAtoms::new();
        let private = atoms.create(20).unwrap();
        let other = atoms.create(20).unwrap();
        let mixed = atoms.resolve_name(20, private, b"Sample", true).unwrap();
        let lower = atoms.resolve_name(20, private, b"sample", true).unwrap();
        assert_ne!(mixed, lower);
        assert_eq!(atoms.resolve_name(21, private, b"Sample", false), Err(ENOENT));
        assert_eq!(atoms.resolve_name(20, other, b"Sample", false), Err(ENOENT));
        assert_eq!(atoms.resolve_id(20, private, mixed, true), Ok(mixed));
        assert_eq!(atoms.resolve_name(20, private, b"Sample", false), Ok(mixed));
        assert_eq!(atoms.usage(20, private, mixed), Ok(2));
        atoms.delete(20, private, mixed).unwrap();
        assert_eq!(atoms.usage(20, private, mixed), Ok(1));
        atoms.delete(20, private, mixed).unwrap();
        assert_eq!(atoms.usage(20, private, mixed), Err(ENOENT));
        assert_eq!(atoms.resolve_name(20, private, b"Other", true), Ok(mixed));
        let next = atoms.resolve_name(20, private, b"Next", true).unwrap();
        assert_ne!(next, lower);
        assert_eq!(atoms.name(20, private, lower).unwrap()[..7], *b"sample\0");
        atoms.reset_process(20);
        assert_eq!(atoms.usage(20, private, lower), Err(ENOENT));
    }

    #[test]
    fn numeric_atoms_are_implicit_and_the_system_table_is_shared() {
        let mut atoms = SessionAtoms::new();
        let long = [b'x'; NAME_BYTES];
        let id = atoms.resolve_name(20, SYSTEM_TABLE, &long, true).unwrap();
        assert_eq!(atoms.resolve_name(21, SYSTEM_TABLE, &long, false), Ok(id));
        assert_eq!(atoms.length(21, SYSTEM_TABLE, id), Ok(255));
        assert_eq!(&atoms.name(21, SYSTEM_TABLE, id).unwrap()[..NAME_BYTES], &long);
        assert_eq!(atoms.resolve_id(21, SYSTEM_TABLE, 49151, true), Ok(49151));
        assert_eq!(atoms.length(21, SYSTEM_TABLE, 49151), Ok(6));
        assert_eq!(atoms.usage(21, SYSTEM_TABLE, 49151), Ok(u16::MAX));
        assert_eq!(&atoms.name(21, SYSTEM_TABLE, 49151).unwrap()[..7], b"#49151\0");
        assert_eq!(atoms.resolve_id(21, SYSTEM_TABLE, 0, true), Err(ENOENT));
        assert_eq!(atoms.delete(21, SYSTEM_TABLE, 49151), Ok(()));
        atoms.reset_process(20);
        assert_eq!(atoms.usage(21, SYSTEM_TABLE, id), Ok(1));
        atoms.destroy(21, SYSTEM_TABLE).unwrap();
        assert_eq!(atoms.usage(20, SYSTEM_TABLE, id), Err(ENOENT));
        assert_eq!(atoms.usage(20, SYSTEM_TABLE, 49151), Ok(u16::MAX));
    }
}
