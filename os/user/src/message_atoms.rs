use crate::{EINVAL, ENOSPC};

const FIRST_STRING_ATOM: u32 = 0xc000;
const LAST_STRING_ATOM: u32 = 0xffff;
pub const MESSAGE_NAME_MAX: usize = u8::MAX as usize;
pub const FIRST_CLIPBOARD_NAME: u32 = FIRST_STRING_ATOM - 1;

pub(crate) struct MessageAtoms<'a> {
    names: &'a mut [u8],
    used: usize,
}

impl<'a> MessageAtoms<'a> {
    pub(crate) fn new(names: &'a mut [u8]) -> Self {
        Self { names, used: 0 }
    }

    pub(crate) fn register(&mut self, name: &[u8]) -> Result<u32, u32> {
        if name.is_empty() || name.len() > MESSAGE_NAME_MAX || name.contains(&0) {
            return Err(EINVAL);
        }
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

        let mut atom = FIRST_STRING_ATOM;
        for candidate in self.names() {
            if candidate.len() == name.len()
                && candidate.iter().copied().map(uppercase).eq(name.iter().copied().map(uppercase))
            {
                return Ok(atom);
            }
            atom += 1;
        }
        if atom > LAST_STRING_ATOM {
            return Err(ENOSPC);
        }
        let end = self.used + 1 + name.len();
        let record = self.names.get_mut(self.used..end).ok_or(ENOSPC)?;
        record[0] = name.len() as u8;
        record[1..].copy_from_slice(name);
        self.used = end;
        Ok(atom)
    }

    pub(crate) fn clipboard_name(&self, format: u32) -> &[u8] {
        match format {
            // USER 17:03CC forwards this last integer atom to KERNEL.GetAtomName.
            FIRST_CLIPBOARD_NAME => b"#49151",
            FIRST_STRING_ATOM..=LAST_STRING_ATOM => self
                .names()
                .nth((format - FIRST_STRING_ATOM) as usize)
                .unwrap_or_default(),
            _ => b"",
        }
    }

    fn names(&self) -> impl Iterator<Item = &[u8]> {
        let mut stored = &self.names[..self.used];
        core::iter::from_fn(move || {
            let (&length, tail) = stored.split_first()?;
            let (name, rest) = tail.split_at(usize::from(length));
            stored = rest;
            Some(name)
        })
    }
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
        let mut storage = [0; 256];
        let mut atoms = MessageAtoms::new(&mut storage);
        assert_eq!(atoms.register(b"#49151"), Ok(49151));
        assert_eq!(atoms.register(b"#65537"), Ok(1));
        for name in [b"".as_slice(), b"#", b"#0", b"#49152", &[b'x'; 256]] {
            assert_eq!(atoms.register(name), Err(EINVAL));
        }
        assert_eq!(atoms.register(&[b'a'; 255]), Ok(0xc000));
        assert_eq!(atoms.register(b"#text"), Err(ENOSPC));
        assert_eq!(atoms.register(&[b'A'; 255]), Ok(0xc000));
        assert_eq!(atoms.clipboard_name(0xc000), &[b'a'; 255]);
        assert_eq!(atoms.clipboard_name(0xbfff), b"#49151");
        for id in [1, 0xbffe, 0xc001, 0x1c000] {
            assert!(atoms.clipboard_name(id).is_empty());
        }
    }
}
