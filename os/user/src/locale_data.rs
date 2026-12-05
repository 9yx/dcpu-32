//! Portable records shared by localedef and the guest locale loader.

use core::ffi::CStr;

pub const DIRECTORY: &[u8] = b"/usr/lib/locale";
pub const MESSAGE_CATEGORY: &[u8] = b"LC_MESSAGES";
pub const NUMERIC_CATEGORY: &[u8] = b"LC_NUMERIC";
pub const MONETARY_CATEGORY: &[u8] = b"LC_MONETARY";
pub const NAME_CAPACITY: usize = 64;
pub const RECORD_MAX: usize = 4096;
pub const STOP_GROUPING: u8 = 0xff;
const MESSAGE_MAGIC: &[u8] = b"DCPU32-LOCALE\x01M";
const NUMERIC_MAGIC: &[u8] = b"DCPU32-LOCALE\x01N";
const MONETARY_MAGIC: &[u8] = b"DCPU32-LOCALE\x01$";

pub const MONETARY_STRINGS: [&[u8]; 7] = [
    b"int_curr_symbol", b"currency_symbol", b"mon_decimal_point", b"mon_thousands_sep",
    b"mon_grouping", b"positive_sign", b"negative_sign",
];
pub const MONETARY_SETTINGS: [(&[u8], u8); 14] = [
    (b"int_frac_digits", 126), (b"frac_digits", 126),
    (b"p_cs_precedes", 1), (b"p_sep_by_space", 2), (b"p_sign_posn", 4),
    (b"n_cs_precedes", 1), (b"n_sep_by_space", 2), (b"n_sign_posn", 4),
    (b"int_p_cs_precedes", 1), (b"int_p_sep_by_space", 2), (b"int_p_sign_posn", 4),
    (b"int_n_cs_precedes", 1), (b"int_n_sep_by_space", 2), (b"int_n_sign_posn", 4),
];

#[derive(Clone, Copy)]
pub struct Monetary<'a> {
    pub international: &'a CStr,
    pub currency: &'a CStr,
    pub radix: &'a CStr,
    pub thousands: &'a CStr,
    pub grouping: &'a CStr,
    pub positive: &'a CStr,
    pub negative: &'a CStr,
    pub settings: [u8; MONETARY_SETTINGS.len()],
}

impl<'a> Monetary<'a> {
    pub fn from_record(record: &'a [u8]) -> Option<Self> {
        if record.len() > RECORD_MAX {
            return None;
        }
        let payload = record.strip_prefix(MONETARY_MAGIC)?;
        let (settings, mut tail) = payload.split_first_chunk()?;
        let mut strings = [c""; MONETARY_STRINGS.len()];
        for field in &mut strings {
            *field = CStr::from_bytes_until_nul(tail).ok()?;
            tail = &tail[field.to_bytes_with_nul().len()..];
        }
        let money = Self::from_fields(strings, *settings);
        (tail.is_empty() && money.valid()).then_some(money)
    }

    pub fn from_fields(
        [international, currency, radix, thousands, grouping, positive, negative]: [&'a CStr; MONETARY_STRINGS.len()],
        settings: [u8; MONETARY_SETTINGS.len()],
    ) -> Self {
        Self { international, currency, radix, thousands, grouping, positive, negative, settings }
    }

    fn valid(self) -> bool {
        let international = self.international.to_bytes();
        (international.is_empty()
            || (matches!(international.len(), 4..=7) && international[..3].iter().all(u8::is_ascii_uppercase)))
            && (self.radix.is_empty() || self.radix != self.thousands)
            && valid_grouping(self.grouping)
            && self.settings.iter().zip(MONETARY_SETTINGS).all(|(&value, (_, max))| value <= max || value == u8::MAX)
    }

    pub fn write_record<'out>(self, output: &'out mut [u8]) -> Option<&'out [u8]> {
        if !self.valid() {
            return None;
        }
        write_parts(output, &[
            MONETARY_MAGIC, &self.settings, self.international.to_bytes_with_nul(), self.currency.to_bytes_with_nul(),
            self.radix.to_bytes_with_nul(), self.thousands.to_bytes_with_nul(), self.grouping.to_bytes_with_nul(),
            self.positive.to_bytes_with_nul(), self.negative.to_bytes_with_nul(),
        ])
    }
}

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
        if record.len() > RECORD_MAX {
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
        write_parts(output, &[MESSAGE_MAGIC, self.yes.to_bytes_with_nul(), self.no.to_bytes_with_nul()])
    }
}

#[derive(Clone, Copy)]
pub struct Numeric<'a> {
    pub radix: &'a CStr,
    pub thousands: &'a CStr,
    pub grouping: &'a CStr,
    pub separator: Option<char>,
}

impl Numeric<'_> {
    pub fn from_record(record: &[u8]) -> Option<Numeric<'_>> {
        if record.len() > RECORD_MAX {
            return None;
        }
        let payload = record.strip_prefix(NUMERIC_MAGIC)?;
        let (scalar, strings) = payload.split_first_chunk::<4>()?;
        let separator = match u32::from_le_bytes(*scalar) {
            0 => None,
            scalar => Some(char::from_u32(scalar)?),
        };
        let radix = CStr::from_bytes_until_nul(strings).ok()?;
        let strings = &strings[radix.to_bytes_with_nul().len()..];
        let thousands = CStr::from_bytes_until_nul(strings).ok()?;
        let grouping = CStr::from_bytes_with_nul(&strings[thousands.to_bytes_with_nul().len()..]).ok()?;
        let number = Numeric { radix, thousands, grouping, separator };
        number.valid().then_some(number)
    }

    fn valid(self) -> bool {
        matches!(self.radix.to_bytes(), [byte] if byte.is_ascii())
            && self.thousands.to_bytes().len() <= 4
            && self.thousands.is_empty() == self.separator.is_none()
            && self.separator != Some('\0')
            && self.radix != self.thousands
            && valid_grouping(self.grouping)
    }

    pub fn write_record<'a>(self, output: &'a mut [u8]) -> Option<&'a [u8]> {
        if !self.valid() {
            return None;
        }
        let scalar = self.separator.map_or(0, u32::from).to_le_bytes();
        write_parts(output, &[
            NUMERIC_MAGIC, &scalar, self.radix.to_bytes_with_nul(),
            self.thousands.to_bytes_with_nul(), self.grouping.to_bytes_with_nul(),
        ])
    }
}

fn valid_grouping(grouping: &CStr) -> bool {
    let groups = grouping.to_bytes();
    groups.strip_suffix(&[STOP_GROUPING]).unwrap_or(groups).iter().all(|&group| (1..=126).contains(&group))
}

fn write_parts<'a>(output: &'a mut [u8], parts: &[&[u8]]) -> Option<&'a [u8]> {
    let length = parts.iter().try_fold(0usize, |total, part| total.checked_add(part.len()))?;
    if length > RECORD_MAX {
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
