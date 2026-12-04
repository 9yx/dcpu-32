//! Session-wide NE font registrations exported by the graphics service.

use dcpu32_gdi::font::{font_module_count, MAX_SESSION_FONTS};

use crate::{EBADF, EBUSY, EINVAL, ENOENT, ENOSPC, EOVERFLOW, PATH_MAX};

pub const FONT_CATALOG_PATH: &[u8] = b"/dev/gdifonts";
pub const FONT_CONTROL_PATH: &[u8] = b"/dev/gdifontctl";
pub const GPI_FONT_CATALOG_PATH: &[u8] = b"/dev/gpifonts";
pub const GPI_FONT_REFERENCE_PATH: &[u8] = b"/dev/gpifontref";
pub const GPI_FONT_CONTROL_PATH: &[u8] = b"/dev/gpifontctl";
pub const FONT_COMMAND_BYTES: usize = 8;
pub const FONT_RECORD_BYTES: usize = 16;

#[derive(Clone, Copy)]
pub struct FontRecordHeader {
    pub id: u32,
    pub loads: u32,
    pub name_bytes: u32,
    pub module_bytes: u32,
}

impl FontRecordHeader {
    pub fn decode(bytes: &[u8; FONT_RECORD_BYTES]) -> Self {
        Self {
            id: word(bytes, 0),
            loads: word(bytes, 4),
            name_bytes: word(bytes, 8),
            module_bytes: word(bytes, 12),
        }
    }

    fn encode(self, bytes: &mut [u8]) {
        for (slot, value) in
            bytes
                .chunks_exact_mut(4)
                .zip([self.id, self.loads, self.name_bytes, self.module_bytes])
        {
            slot.copy_from_slice(&value.to_le_bytes());
        }
    }
}

#[derive(Clone, Copy)]
enum Upload {
    Ready,
    Module {
        start: usize,
        data: usize,
        end: usize,
        sent: usize,
        offset: u64,
        duplicate: bool,
    },
    Finished,
}

pub(super) struct FontSession<'a> {
    bytes: &'a mut [u8],
    validate: fn(&[u8]) -> bool,
    used: usize,
    next_id: u32,
    readers: u32,
    references: [Option<(u32, u32)>; MAX_SESSION_FONTS],
    upload: Option<Upload>,
}

impl<'a> FontSession<'a> {
    pub(super) const fn new(bytes: &'a mut [u8]) -> Self {
        Self::with_validator(bytes, |module| font_module_count(module).is_ok_and(|count| count != 0))
    }

    pub(super) const fn with_validator(bytes: &'a mut [u8], validate: fn(&[u8]) -> bool) -> Self {
        Self {
            bytes,
            validate,
            used: 0,
            next_id: 1,
            readers: 0,
            references: [None; MAX_SESSION_FONTS],
            upload: None,
        }
    }

    pub(super) fn open_reader(&mut self) -> Result<(), u32> {
        if self.upload.is_some() {
            return Err(EBUSY);
        }
        self.readers = self.readers.checked_add(1).ok_or(EOVERFLOW)?;
        Ok(())
    }

    pub(super) fn close_reader(&mut self) {
        self.readers -= 1;
    }

    pub(super) fn open_writer(&mut self) -> Result<(), u32> {
        if self.upload.is_some() || self.readers != 0 {
            return Err(EBUSY);
        }
        self.upload = Some(Upload::Ready);
        Ok(())
    }

    pub(super) fn close_writer(&mut self) {
        self.upload = None;
        self.reclaim();
    }

    fn record_end(&self, start: usize) -> usize {
        start + FONT_RECORD_BYTES + word(self.bytes, start + 8) as usize
            + word(self.bytes, start + 12) as usize
    }

    fn records(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        let mut start = 0;
        core::iter::from_fn(move || {
            if start == self.used {
                return None;
            }
            let record = (start, self.record_end(start));
            start = record.1;
            Some(record)
        })
    }

    pub(super) fn modules(&self) -> impl Iterator<Item = u32> + '_ {
        self.records().filter_map(|(start, _)| {
            (word(self.bytes, start + 4) != 0).then(|| word(self.bytes, start))
        })
    }

    pub(super) fn retain(&mut self, id: u32) -> Result<(), u32> {
        if !self.modules().any(|module| module == id) {
            return Err(ENOENT);
        }
        if let Some((_, count)) = self.references.iter_mut().flatten().find(|(module, _)| *module == id) {
            *count = count.checked_add(1).ok_or(EOVERFLOW)?;
        } else {
            *self.references.iter_mut().find(|entry| entry.is_none()).ok_or(ENOSPC)? = Some((id, 1));
        }
        Ok(())
    }

    pub(super) fn release(&mut self, id: u32) {
        if let Some(entry) = self.references.iter_mut().find(|entry| entry.is_some_and(|(module, _)| module == id)) {
            if let Some((module, count)) = *entry {
                *entry = (count > 1).then(|| (module, count - 1));
            }
        }
        if self.upload.is_none() {
            self.reclaim();
        }
    }

    fn has_reference(&self, id: u32) -> bool {
        self.references.iter().flatten().any(|&(module, _)| module == id)
    }

    fn remove(&mut self, start: usize, end: usize) {
        self.bytes.copy_within(end..self.used, start);
        self.used -= end - start;
    }

    fn reclaim(&mut self) {
        let mut start = 0;
        while start < self.used {
            let end = self.record_end(start);
            if word(self.bytes, start + 4) == 0 && !self.has_reference(word(self.bytes, start)) {
                self.remove(start, end);
            } else {
                start = end;
            }
        }
    }

    pub(super) fn read(&self, mut offset: u64, output: &mut [u8]) -> usize {
        let mut used = 0;
        for (start, end) in self.records() {
            if word(self.bytes, start + 4) == 0 {
                continue;
            }
            let length = end - start;
            if offset >= length as u64 {
                offset -= length as u64;
                continue;
            }
            let start = start + offset as usize;
            let count = (end - start).min(output.len() - used);
            output[used..used + count].copy_from_slice(&self.bytes[start..start + count]);
            used += count;
            if used == output.len() {
                break;
            }
            offset = 0;
        }
        used
    }

    pub(super) fn write(&mut self, offset: u64, input: &[u8]) -> Result<usize, u32> {
        let upload = self.upload.ok_or(EBADF)?;
        if input.is_empty() {
            return Ok(0);
        }
        match upload {
            Upload::Ready if offset == 0 => self.begin(input)?,
            Upload::Module {
                start,
                data,
                end,
                sent,
                offset: expected,
                duplicate,
            } if offset == expected => {
                let next = sent.checked_add(input.len()).ok_or(EOVERFLOW)?;
                if next > end {
                    return Err(EINVAL);
                }
                if duplicate {
                    if self.bytes[sent..next] != *input {
                        return Err(EINVAL);
                    }
                } else {
                    self.bytes[sent..next].copy_from_slice(input);
                }
                if next == end {
                    if duplicate {
                        let loads = word(self.bytes, start + 4)
                            .checked_add(1)
                            .ok_or(EOVERFLOW)?;
                        self.bytes[start + 4..start + 8].copy_from_slice(&loads.to_le_bytes());
                    } else {
                        if !(self.validate)(&self.bytes[data..end]) {
                            return Err(EINVAL);
                        }
                        self.next_id += 1;
                        self.used = end;
                    }
                    self.upload = Some(Upload::Finished);
                } else {
                    self.upload = Some(Upload::Module {
                        start,
                        data,
                        end,
                        sent: next,
                        offset: offset + input.len() as u64,
                        duplicate,
                    });
                }
            }
            _ => return Err(EINVAL),
        }
        Ok(input.len())
    }

    fn begin(&mut self, input: &[u8]) -> Result<(), u32> {
        let (command, name) = input.split_at_checked(FONT_COMMAND_BYTES).ok_or(EINVAL)?;
        if name.is_empty()
            || name.len() > PATH_MAX
            || name.contains(&0)
            || name.len() != word(command, 0) as usize
        {
            return Err(EINVAL);
        }
        let module_bytes = word(command, 4) as usize;
        let mut start = 0;
        let mut records = 0;
        while start < self.used {
            let loads = word(self.bytes, start + 4);
            let name_bytes = word(self.bytes, start + 8) as usize;
            let len = word(self.bytes, start + 12) as usize;
            let key = start + FONT_RECORD_BYTES;
            let data = key + name_bytes;
            let end = data + len;
            if self.bytes[key..data].eq_ignore_ascii_case(name) {
                if module_bytes == 0 {
                    if loads == 0 {
                        return Err(ENOENT);
                    }
                    if loads == 1 && !self.has_reference(word(self.bytes, start)) {
                        self.remove(start, end);
                    } else {
                        self.bytes[start + 4..start + 8]
                            .copy_from_slice(&(loads - 1).to_le_bytes());
                    }
                    self.upload = Some(Upload::Finished);
                    return Ok(());
                }
                if len != module_bytes {
                    return Err(EINVAL);
                }
                self.upload = Some(Upload::Module {
                    start,
                    data,
                    end,
                    sent: data,
                    offset: input.len() as u64,
                    duplicate: true,
                });
                return Ok(());
            }
            start = end;
            records += 1;
        }
        if module_bytes == 0 {
            return Err(ENOENT);
        }
        if records == MAX_SESSION_FONTS {
            return Err(ENOSPC);
        }
        self.next_id.checked_add(1).ok_or(EOVERFLOW)?;
        let key = start + FONT_RECORD_BYTES;
        let data = key + name.len();
        let end = data
            .checked_add(module_bytes)
            .filter(|&end| end <= self.bytes.len())
            .ok_or(ENOSPC)?;
        FontRecordHeader {
            id: self.next_id,
            loads: 1,
            name_bytes: name.len() as u32,
            module_bytes: module_bytes as u32,
        }
        .encode(&mut self.bytes[start..key]);
        self.bytes[key..data].copy_from_slice(name);
        self.upload = Some(Upload::Module {
            start,
            data,
            end,
            sent: data,
            offset: input.len() as u64,
            duplicate: false,
        });
        Ok(())
    }
}

fn word(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MODULE: &[u8] = include_bytes!("../../../gdi/tests/fixtures/probe.fon");

    fn header(name: &[u8; 9], bytes: usize) -> [u8; FONT_COMMAND_BYTES + 9] {
        let mut header = [0; FONT_COMMAND_BYTES + 9];
        header[..4].copy_from_slice(&9u32.to_le_bytes());
        header[4..8].copy_from_slice(&(bytes as u32).to_le_bytes());
        header[8..].copy_from_slice(name);
        header
    }

    #[test]
    fn uploads_publish_once_and_remove_one_reference_without_reusing_ids() {
        let mut storage = [0; FONT_RECORD_BYTES + 9 + MODULE.len()];
        let mut session = FontSession::new(&mut storage);
        let add = header(b"probe.fon", MODULE.len());
        session.open_writer().unwrap();
        assert_eq!(session.open_reader(), Err(EBUSY));
        session.write(0, &add).unwrap();
        session.write(add.len() as u64, &MODULE[..32]).unwrap();
        session.close_writer();
        let mut record = [0; FONT_RECORD_BYTES];
        assert_eq!(session.read(0, &mut record), 0);

        let upload = |session: &mut FontSession<'_>, add: &[u8]| {
            session.open_writer().unwrap();
            session.write(0, add).unwrap();
            assert_eq!(session.write(add.len() as u64 + 1, MODULE), Err(EINVAL));
            session.write(add.len() as u64, MODULE).unwrap();
            session.close_writer();
        };
        upload(&mut session, &add);
        upload(&mut session, &header(b"PROBE.FON", MODULE.len()));
        session.open_reader().unwrap();
        assert_eq!(session.open_writer(), Err(EBUSY));
        assert_eq!(session.read(0, &mut record), FONT_RECORD_BYTES);
        let original = FontRecordHeader::decode(&record);
        assert_eq!((original.id, original.loads), (1, 2));
        session.close_reader();

        let remove = header(b"PrObE.FoN", 0);
        for count in [1, 0] {
            session.open_writer().unwrap();
            session.write(0, &remove).unwrap();
            session.close_writer();
            assert_eq!(session.read(0, &mut record), count * FONT_RECORD_BYTES);
            if count == 1 {
                assert_eq!(FontRecordHeader::decode(&record).loads, 1);
            }
        }
        upload(&mut session, &add);
        assert_eq!(session.read(0, &mut record), FONT_RECORD_BYTES);
        assert_eq!(FontRecordHeader::decode(&record).id, 2);
    }

    #[test]
    fn last_unload_hides_a_referenced_module_until_its_last_reference_closes() {
        let mut storage = [0; FONT_RECORD_BYTES + 9 + MODULE.len()];
        let mut session = FontSession::new(&mut storage);
        let add = header(b"probe.fon", MODULE.len());
        let remove = header(b"probe.fon", 0);
        let upload = |session: &mut FontSession<'_>| {
            session.open_writer().unwrap();
            session.write(0, &add).unwrap();
            session.write(add.len() as u64, MODULE).unwrap();
            session.close_writer();
        };
        upload(&mut session);
        let id = session.modules().next().unwrap();
        session.retain(id).unwrap();
        session.retain(id).unwrap();
        session.open_writer().unwrap();
        session.write(0, &remove).unwrap();
        session.close_writer();
        assert!(session.modules().next().is_none());
        assert_eq!(session.read(0, &mut [0; FONT_RECORD_BYTES]), 0);
        assert_eq!(session.retain(id), Err(ENOENT));
        assert_ne!(session.used, 0);

        upload(&mut session);
        assert_eq!(session.modules().next(), Some(id));
        session.open_writer().unwrap();
        session.write(0, &remove).unwrap();
        session.release(id);
        session.close_writer();
        assert_ne!(session.used, 0);
        session.release(id);
        assert_eq!(session.used, 0);

        upload(&mut session);
        assert_ne!(session.modules().next(), Some(id));
    }

    #[test]
    fn invalid_or_mismatched_font_bytes_leave_the_snapshot_unchanged() {
        let mut storage = [0; FONT_RECORD_BYTES + 9 + MODULE.len()];
        let mut session = FontSession::new(&mut storage);
        let add = header(b"probe.fon", MODULE.len());
        let mut invalid = [0; MODULE.len()];
        session.open_writer().unwrap();
        session.write(0, &add).unwrap();
        assert_eq!(session.write(add.len() as u64, &invalid), Err(EINVAL));
        assert_eq!(session.used, 0);
        session.write(add.len() as u64, MODULE).unwrap();
        session.close_writer();

        invalid.copy_from_slice(MODULE);
        invalid[0] ^= 1;
        session.open_writer().unwrap();
        session.write(0, &add).unwrap();
        assert_eq!(session.write(add.len() as u64, &invalid), Err(EINVAL));
        session.close_writer();
        let mut record = [0; FONT_RECORD_BYTES];
        assert_eq!(session.read(0, &mut record), FONT_RECORD_BYTES);
        assert_eq!(FontRecordHeader::decode(&record).loads, 1);
    }
}
