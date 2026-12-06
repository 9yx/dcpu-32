//! Update SCCS v4 administrative records without changing the delta table or weave.
use alloc::{collections::BTreeMap, vec::Vec};

use super::{DecodeError, FORMAT, control, inspect, line_offset, number, read_deltas, read_header, seal, sid};

#[derive(Default)]
pub(in super::super) struct Changes<'a> {
    pub add_users: Vec<&'a [u8]>,
    pub remove_users: Vec<&'a [u8]>,
    set_flags: BTreeMap<u8, &'a [u8]>,
    remove_flags: BTreeMap<u8, Vec<&'a [u8]>>,
}

impl<'a> Changes<'a> {
    pub fn flag(&mut self, argument: &'a [u8], remove: bool) -> Option<()> {
        let (&name, value) = argument.split_first()?;
        if value.iter().any(|byte| byte.is_ascii_control() && !(name == b'i' && *byte == b'\t')) { return None; }
        let valid = match (name, remove) {
            (b'l', _) => value == b"a" || (remove && value.is_empty())
                || (!value.is_empty() && value.split(|&byte| byte == b',').all(|field| release(field).is_some())),
            (b'b' | b'c' | b'd' | b'f' | b'i' | b'j' | b'm' | b'n' | b'q' | b't' | b'v', true) => value.is_empty(),
            (b'b' | b'j' | b'n', false) => value.is_empty(),
            (b'c', false) => release(value).is_some(),
            (b'f', false) => release(value).is_some_and(|release| release < 9999),
            (b'd', false) => sid(value).is_ok(),
            (b'i', false) => value.is_empty() || super::has_identification(value),
            (b'm' | b'q' | b't' | b'v', false) => true,
            _ => false,
        };
        if !valid { return None; }
        if remove { self.remove_flags.entry(name).or_default().push(value); } else { self.set_flags.insert(name, value); }
        Some(())
    }

    pub fn value(&self, name: u8) -> Option<&'a [u8]> {
        self.set_flags.get(&name).copied().filter(|_| !self.remove_flags.contains_key(&name))
    }

    pub fn is_empty(&self) -> bool {
        self.add_users.is_empty() && self.remove_users.is_empty()
            && self.set_flags.is_empty() && self.remove_flags.is_empty()
    }

    pub fn apply(&self, archive: &[u8], description: Option<&[u8]>) -> Result<Vec<u8>, DecodeError> {
        if description.is_some_and(|text| !super::valid_description(text)) {
            return Err(b"invalid SCCS description");
        }
        let (mut lines, _) = read_deltas(archive)?;
        let header = read_header(archive, &mut lines, None)?;
        let mut output = Vec::with_capacity(archive.len());
        let users_end = append_before(&mut output, archive, 0, header.users);
        if self.add_users.is_empty() && self.remove_users.is_empty() {
            output.extend_from_slice(header.users);
        } else {
            let mut users: Vec<_> = header.users.split_inclusive(|&byte| byte == b'\n')
                .map(|line| line.strip_suffix(b"\n").unwrap_or(line))
                .filter(|line| !self.remove_users.contains(&line.trim_ascii())).collect();
            for &user in &self.add_users {
                if !users.iter().any(|entry| entry.trim_ascii() == user) { users.push(user); }
            }
            for user in users {
                output.extend_from_slice(user);
                output.push(b'\n');
            }
        }

        let flags_end = append_before(&mut output, archive, users_end, header.flags);
        let mut changed = self.set_flags.clone();
        for line in header.flags.split_inclusive(|&byte| byte == b'\n') {
            let (&name, value) = control(line, b'f').and_then(<[u8]>::split_first).ok_or(FORMAT)?;
            if self.remove_flags.contains_key(&name) || self.set_flags.contains_key(&name) {
                if name == b'l' && !self.set_flags.contains_key(&name) {
                    changed.insert(name, value.trim_ascii());
                }
            } else {
                output.extend_from_slice(line);
            }
        }
        for (name, value) in changed {
            if let Some(remove) = self.remove_flags.get(&name) {
                if name == b'l' && !remove.iter().any(|value| value.is_empty() || *value == b"a") {
                    let locks = unlock(value, remove)?;
                    if !locks.is_empty() { write_flag(&mut output, name, &locks); }
                }
            } else {
                write_flag(&mut output, name, value);
            }
        }

        let description_end = append_before(&mut output, archive, flags_end, header.description);
        output.extend_from_slice(description.unwrap_or(header.description));
        output.extend_from_slice(&archive[description_end..]);
        seal(&mut output);
        inspect(&output)?;
        Ok(output)
    }
}

fn append_before(output: &mut Vec<u8>, archive: &[u8], start: usize, section: &[u8]) -> usize {
    let end = line_offset(archive, section);
    output.extend_from_slice(&archive[start..end]);
    end + section.len()
}

fn release(bytes: &[u8]) -> Option<u32> {
    number(bytes).ok().filter(|release| (1..=9999).contains(release))
}

fn unlock(locked: &[u8], removed: &[&[u8]]) -> Result<Vec<u8>, DecodeError> {
    if locked == b"a" { return Err(b"unlock all SCCS releases before locking a subset"); }
    let removed: Vec<_> = removed.iter().flat_map(|list| list.split(|&byte| byte == b',')).filter_map(release).collect();
    let mut result = Vec::new();
    for lock in locked.split(|byte| byte.is_ascii_whitespace() || *byte == b',').filter(|lock| !lock.is_empty()) {
        let release = release(lock).ok_or(FORMAT)?;
        if !removed.contains(&release) {
            if !result.is_empty() { result.push(b' '); }
            result.extend_from_slice(lock);
        }
    }
    Ok(result)
}

fn write_flag(output: &mut Vec<u8>, name: u8, value: &[u8]) {
    output.extend_from_slice(b"\x01f ");
    output.push(name);
    if !value.is_empty() {
        output.push(b' ');
        output.extend_from_slice(value);
    }
    output.push(b'\n');
}
