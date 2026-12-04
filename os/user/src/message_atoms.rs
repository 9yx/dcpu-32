use crate::{EINVAL, ENOSPC};

const FIRST_STRING_ATOM: u32 = 0xc000;
const LAST_STRING_ATOM: u32 = 0xffff;
pub const MESSAGE_NAME_MAX: usize = u8::MAX as usize;
pub const FIRST_CLIPBOARD_NAME: u32 = FIRST_STRING_ATOM - 1;
const RECORD_HEADER: usize = 3;
const PERMANENT: u16 = 0x8000;

pub(crate) struct MessageAtoms<'a> {
    names: &'a mut [u8],
    used: usize,
    next_id: u32,
}

impl<'a> MessageAtoms<'a> {
    pub(crate) const fn new(names: &'a mut [u8]) -> Self {
        Self { names, used: 0, next_id: FIRST_STRING_ATOM }
    }

    pub(crate) fn register(&mut self, name: &[u8], reserved: impl Fn(u32) -> bool) -> Result<u32, u32> {
        validate_name(name)?;
        if let Some(digits) = name.strip_prefix(b"#") {
            if digits.iter().all(u8::is_ascii_digit) {
                // CompuData KERNEL accumulates decimal integer atoms in a word.
                let atom = digits.iter().fold(0u16, |value, &digit| {
                    value.wrapping_mul(10).wrapping_add(u16::from(digit - b'0'))
                });
                let atom = u32::from(atom);
                return (1..FIRST_STRING_ATOM).contains(&atom).then_some(atom).ok_or(EINVAL);
            }
        }

        let id = self.intern(name, reserved)?;
        let offset = self.find(name).unwrap().0;
        self.names[offset + 2] |= (PERMANENT >> 8) as u8;
        Ok(id)
    }

    pub(crate) fn intern(&mut self, name: &[u8], reserved: impl Fn(u32) -> bool) -> Result<u32, u32> {
        if let Some((_, id, _)) = self.find(name) {
            return Ok(id);
        }
        let end = self.used + RECORD_HEADER + name.len();
        if end > self.names.len() {
            return Err(ENOSPC);
        }
        let start = self.next_id;
        let mut id = start;
        loop {
            self.next_id = if id == LAST_STRING_ATOM { FIRST_STRING_ATOM } else { id + 1 };
            if !reserved(id) && !self.records().any(|(_, stored, _, _)| stored == id) {
                break;
            }
            id = self.next_id;
            if id == start {
                return Err(ENOSPC);
            }
        }
        let record = &mut self.names[self.used..end];
        record[0] = name.len() as u8;
        record[1..RECORD_HEADER].copy_from_slice(&((id - FIRST_STRING_ATOM) as u16).to_le_bytes());
        record[RECORD_HEADER..].copy_from_slice(name);
        self.used = end;
        Ok(id)
    }

    pub(crate) fn retain(&mut self, held: impl Fn(&[u8]) -> bool) {
        let mut read = 0;
        let mut write = 0;
        while read < self.used {
            let (len, _, permanent, name) = record(&self.names[read..self.used]);
            if permanent || held(name) {
                self.names.copy_within(read..read + len, write);
                write += len;
            }
            read += len;
        }
        self.used = write;
    }

    pub(crate) fn find(&self, name: &[u8]) -> Option<(usize, u32, bool)> {
        self.records().find_map(|(offset, id, permanent, candidate)| {
            same_name(candidate, name).then_some((offset, id, permanent))
        })
    }

    pub(crate) fn clipboard_name(&self, format: u32, held: impl Fn(&[u8]) -> bool) -> &[u8] {
        match format {
            // USER 17:03CC forwards this last integer atom to KERNEL.GetAtomName.
            FIRST_CLIPBOARD_NAME => b"#49151",
            FIRST_STRING_ATOM..=LAST_STRING_ATOM => self.records()
                .find_map(|(_, id, permanent, name)| (id == format && (permanent || held(name))).then_some(name))
                .unwrap_or_default(),
            _ => b"",
        }
    }

    fn records(&self) -> impl Iterator<Item = (usize, u32, bool, &[u8])> {
        let mut offset = 0;
        core::iter::from_fn(move || {
            if offset == self.used {
                return None;
            }
            let start = offset;
            let (len, id, permanent, name) = record(&self.names[start..self.used]);
            offset += len;
            Some((start, id, permanent, name))
        })
    }
}

fn record(bytes: &[u8]) -> (usize, u32, bool, &[u8]) {
    let len = RECORD_HEADER + usize::from(bytes[0]);
    let tag = u16::from_le_bytes([bytes[1], bytes[2]]);
    (len, FIRST_STRING_ATOM + u32::from(tag & !PERMANENT), tag & PERMANENT != 0, &bytes[RECORD_HEADER..len])
}

pub(crate) fn validate_name(name: &[u8]) -> Result<(), u32> {
    if name.is_empty() || name.len() > MESSAGE_NAME_MAX || name.contains(&0) {
        return Err(EINVAL);
    }
    Ok(())
}

pub(crate) fn same_name(left: &[u8], right: &[u8]) -> bool {
    left.len() == right.len() && left.iter().copied().map(uppercase).eq(right.iter().copied().map(uppercase))
}

fn uppercase(byte: u8) -> u8 {
    match byte {
        b'a'..=b'z' | 0xe0..=0xfe => byte - 0x20,
        _ => byte,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn honors_oem_integer_atoms_and_preserves_existing_names_at_capacity() {
        let mut storage = [0; 258];
        let mut atoms = MessageAtoms::new(&mut storage);
        assert_eq!(atoms.register(b"#49151", |_| false), Ok(49151));
        assert_eq!(atoms.register(b"#65537", |_| false), Ok(1));
        for name in [b"".as_slice(), b"#", b"#0", b"#49152", &[b'x'; 256]] {
            assert_eq!(atoms.register(name, |_| false), Err(EINVAL));
        }
        assert_eq!(atoms.register(&[b'a'; 255], |_| false), Ok(0xc000));
        assert_eq!(atoms.register(b"#text", |_| false), Err(ENOSPC));
        assert_eq!(atoms.register(&[b'A'; 255], |_| false), Ok(0xc000));
        assert_eq!(atoms.clipboard_name(0xc000, |_| false), &[b'a'; 255]);
        assert_eq!(atoms.clipboard_name(0xbfff, |_| false), b"#49151");
        for id in [1, 0xbffe, 0xc001, 0x1c000] {
            assert!(atoms.clipboard_name(id, |_| false).is_empty());
        }
    }
}
