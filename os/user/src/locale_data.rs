//! Portable records shared by localedef and the guest locale loader.

use core::ffi::CStr;

pub const DIRECTORY: &[u8] = b"/usr/lib/locale";
pub const MESSAGE_CATEGORY: &[u8] = b"LC_MESSAGES";
pub const NAME_CAPACITY: usize = 64;
pub const MESSAGE_RECORD_MAX: usize = 4096;
const MESSAGE_MAGIC: &[u8] = b"DCPU32-LOCALE\x01M";

pub fn valid_name(name: &[u8]) -> bool {
    !name.is_empty() && name.len() < NAME_CAPACITY && !matches!(name, b"." | b"..")
        && name.iter().all(|byte| byte.is_ascii_alphanumeric() || b"_.@-".contains(byte))
}

#[derive(Clone, Copy)]
pub struct Messages<'a> {
    pub yes: &'a CStr,
    pub no: &'a CStr,
}

impl Messages<'_> {
    pub const POSIX: Messages<'static> = Messages { yes: c"^[yY]", no: c"^[nN]" };

    pub fn from_record(record: &[u8]) -> Option<Messages<'_>> {
        if record.len() > MESSAGE_RECORD_MAX {
            return None;
        }
        let payload = record.strip_prefix(MESSAGE_MAGIC)?;
        let yes = CStr::from_bytes_until_nul(payload).ok()?;
        let no = CStr::from_bytes_with_nul(&payload[yes.to_bytes_with_nul().len()..]).ok()?;
        if yes.is_empty() || no.is_empty() {
            return None;
        }
        Some(Messages { yes, no })
    }

    pub fn write_record<'a>(self, output: &'a mut [u8]) -> Option<&'a [u8]> {
        if self.yes.is_empty() || self.no.is_empty() {
            return None;
        }
        let parts = [MESSAGE_MAGIC, self.yes.to_bytes_with_nul(), self.no.to_bytes_with_nul()];
        let length = parts.iter().try_fold(0usize, |total, part| total.checked_add(part.len()))?;
        if length > MESSAGE_RECORD_MAX {
            return None;
        }
        let output = output.get_mut(..length)?;
        let mut tail = &mut *output;
        for part in parts {
            let (field, rest) = tail.split_at_mut(part.len());
            field.copy_from_slice(part);
            tail = rest;
        }
        Some(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn message_record_has_one_version_and_two_complete_strings() {
        let mut output = [0; 128];
        let messages = Messages { yes: c"^[дД]", no: c"^[нН]" };
        let record = messages.write_record(&mut output).unwrap();
        let read = Messages::from_record(record).unwrap();
        assert_eq!((read.yes, read.no), (messages.yes, messages.no));
        assert!(Messages::from_record(&record[..record.len() - 1]).is_none());
        assert!(Messages::from_record(&record[1..]).is_none());
    }
}
