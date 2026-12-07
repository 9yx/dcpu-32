//! Portable records shared by localedef and the guest locale loader.

use core::ffi::CStr;
use crate::encoding::conversion::LocaleCodeset;

mod width;
pub mod classes;
pub mod collation;
pub use width::{CTYPE_CATEGORY, WidthRecord, read_width_record, write_width_record};

pub const DIRECTORY: &[u8] = b"/usr/lib/locale";
pub const MESSAGE_CATEGORY: &[u8] = b"LC_MESSAGES";
pub const NUMERIC_CATEGORY: &[u8] = b"LC_NUMERIC";
pub const MONETARY_CATEGORY: &[u8] = b"LC_MONETARY";
pub const TIME_CATEGORY: &[u8] = b"LC_TIME";
pub const NAME_CAPACITY: usize = 64;
pub const RECORD_MAX: usize = 4096;
pub const STOP_GROUPING: u8 = 0xff;
const MESSAGE_RECORD: TextRecord = TextRecord { legacy: b"DCPU32-LOCALE\x01M", encoded: b"DCPU32-LOCALE\x02M" };
const NUMERIC_RECORD: TextRecord = TextRecord { legacy: b"DCPU32-LOCALE\x01N", encoded: b"DCPU32-LOCALE\x02N" };
const MONETARY_RECORD: TextRecord = TextRecord { legacy: b"DCPU32-LOCALE\x01$", encoded: b"DCPU32-LOCALE\x02$" };
const GREGORIAN_TIME_MAGIC: &[u8] = b"DCPU32-LOCALE\x01T";
const ALT_DIGITS_TIME_MAGIC: &[u8] = b"DCPU32-LOCALE\x02T";
const TIME_MAGIC: &[u8] = b"DCPU32-LOCALE\x03T";
const ENCODED_TIME_MAGIC: &[u8] = b"DCPU32-LOCALE\x04T";
pub const ALT_DIGITS_MAX: usize = 100;
pub const ERA_KEYWORDS: [&[u8]; 4] = [b"era", b"era_d_t_fmt", b"era_d_fmt", b"era_t_fmt"];

pub const TIME_KEYWORDS: [(&[u8], usize); 11] = [
    (b"d_t_fmt", 1), (b"d_fmt", 1), (b"t_fmt", 1), (b"t_fmt_ampm", 1), (b"am_pm", 2),
    (b"day", 7), (b"abday", 7), (b"mon", 12), (b"abmon", 12), (b"alt_mon", 12), (b"ab_alt_mon", 12),
];
const GREGORIAN_TIME_FIELDS: usize = 68;
const ALT_DIGITS_TIME_FIELDS: usize = GREGORIAN_TIME_FIELDS + 1;
pub const TIME_FIELDS: usize = ALT_DIGITS_TIME_FIELDS + ERA_KEYWORDS.len();
pub type TimeFields<'a> = [&'a CStr; TIME_FIELDS];

pub struct TimeRecord<'a> {
    pub fields: TimeFields<'a>,
    pub codeset: LocaleCodeset,
}

pub fn posix_time_fields() -> TimeFields<'static> {
    time_fields(&crate::calendar::locale::POSIX_TIME)
}

pub(crate) fn time_fields(locale: &crate::calendar::locale::TimeLocale) -> TimeFields<'static> {
    let mut fields = [c""; TIME_FIELDS];
    fields[..6].copy_from_slice(&[locale.date_time, locale.date, locale.time, locale.time_ampm, locale.am, locale.pm]);
    fields[6..13].copy_from_slice(&locale.weekdays);
    fields[13..20].copy_from_slice(&locale.short_weekdays);
    fields[20..32].copy_from_slice(&locale.months);
    fields[32..44].copy_from_slice(&locale.short_months);
    fields[44..56].copy_from_slice(&locale.standalone_months);
    fields[56..68].copy_from_slice(&locale.short_standalone_months);
    fields[68] = locale.alternate_digits;
    fields[69..].copy_from_slice(&[locale.eras, locale.era_date_time, locale.era_date, locale.era_time]);
    fields
}

pub fn read_time_record(record: &[u8]) -> Option<TimeRecord<'_>> {
    if record.len() > RECORD_MAX {
        return None;
    }
    let (mut tail, count, codeset) = if let Some(tail) = record.strip_prefix(GREGORIAN_TIME_MAGIC) {
        (tail, GREGORIAN_TIME_FIELDS, LocaleCodeset::UTF8)
    } else if let Some(tail) = record.strip_prefix(ALT_DIGITS_TIME_MAGIC) {
        (tail, ALT_DIGITS_TIME_FIELDS, LocaleCodeset::UTF8)
    } else if let Some(tail) = record.strip_prefix(TIME_MAGIC) {
        (tail, TIME_FIELDS, LocaleCodeset::UTF8)
    } else {
        let tail = record.strip_prefix(ENCODED_TIME_MAGIC)?;
        let name = CStr::from_bytes_until_nul(tail).ok()?;
        let codeset = LocaleCodeset::named(name.to_bytes())?;
        (&tail[name.to_bytes_with_nul().len()..], TIME_FIELDS, codeset)
    };
    let mut fields = [c""; TIME_FIELDS];
    for field in &mut fields[..count] {
        *field = CStr::from_bytes_until_nul(tail).ok()?;
        tail = &tail[field.to_bytes_with_nul().len()..];
    }
    (tail.is_empty() && valid_time(&fields, codeset)).then_some(TimeRecord { fields, codeset })
}

pub fn write_time_record<'a>(
    fields: &TimeFields<'_>, codeset: LocaleCodeset, output: &'a mut [u8],
) -> Option<&'a [u8]> {
    if !valid_time(fields, codeset) {
        return None;
    }
    let mut parts = [TIME_MAGIC; TIME_FIELDS + 3];
    for (part, field) in parts[3..].iter_mut().zip(fields) {
        *part = field.to_bytes_with_nul();
    }
    if codeset.name() == b"UTF-8" {
        write_parts(output, &parts[2..])
    } else {
        parts[..3].copy_from_slice(&[ENCODED_TIME_MAGIC, codeset.name(), b"\0"]);
        write_parts(output, &parts)
    }
}

fn valid_time(fields: &TimeFields<'_>, codeset: LocaleCodeset) -> bool {
    if fields.iter().any(|field| !field.to_str().is_ok_and(|text| codeset.represents(text)))
        || fields[6..GREGORIAN_TIME_FIELDS].iter().any(|field| field.is_empty())
        || fields[GREGORIAN_TIME_FIELDS].to_bytes().split(|&byte| byte == b';').count() > ALT_DIGITS_MAX
    {
        return false;
    }
    // Four ordinary templates, three era-specific templates, and the set of %EY patterns.
    let templates = [&fields[0], &fields[1], &fields[2], &fields[3], &fields[70], &fields[71], &fields[72]];
    let mut dependencies = [[0usize; 8]; 8];
    let mut lengths = [0; 8];
    for (index, template) in templates.iter().enumerate() {
        let pattern = template.to_bytes();
        lengths[index] = pattern.len();
        if !template_edges(pattern, fields, &mut dependencies[index]) { return false; }
    }
    let eras = fields[69].to_bytes();
    for entry in eras.split(|&byte| byte == b';').filter(|_| !eras.is_empty()) {
        let Some(era) = crate::calendar::era::Era::parse(entry) else { return false };
        lengths[7] += era.pattern.len();
        if !template_edges(era.pattern, fields, &mut dependencies[7]) { return false; }
    }
    (0..8).all(|index| template_cost(index, 0, &lengths, &dependencies).is_some())
}

fn template_edges(pattern: &[u8], fields: &TimeFields<'_>, edges: &mut [usize; 8]) -> bool {
    let mut bytes = pattern.iter().copied();
    while let Some(byte) = bytes.next() {
        if byte != b'%' { continue; }
        let Some(mut item) = bytes.next() else { return false };
        if matches!(item, b'+' | b'0') {
            let Some(next) = bytes.next() else { return false };
            item = next;
        }
        while item.is_ascii_digit() {
            let Some(next) = bytes.next() else { return false };
            item = next;
        }
        let era = item == b'E';
        if matches!(item, b'E' | b'O') {
            let Some(modified) = bytes.next() else { return false };
            item = modified;
        }
        if let Some(index) = b"cxXr".iter().position(|&directive| directive == item) {
            let index = if era && index < 3 && !fields[70 + index].is_empty() { index + 4 } else { index };
            edges[index] += 1;
        } else if era && item == b'Y' && !fields[69].is_empty() {
            edges[7] += 1;
        }
    }
    true
}

fn template_cost(index: usize, active: u8, lengths: &[usize; 8], dependencies: &[[usize; 8]; 8]) -> Option<usize> {
    let bit = 1 << index;
    if active & bit != 0 {
        return None;
    }
    let mut cost = lengths[index];
    for (nested, &calls) in dependencies[index].iter().enumerate().filter(|(_, calls)| **calls != 0) {
        let nested = template_cost(nested, active | bit, lengths, dependencies)?;
        cost += calls * nested;
        if cost > RECORD_MAX {
            return None;
        }
    }
    Some(cost)
}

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

struct TextRecord {
    legacy: &'static [u8],
    encoded: &'static [u8],
}

impl TextRecord {
    fn read<'a>(&self, record: &'a [u8]) -> Option<(Option<LocaleCodeset>, &'a [u8])> {
        if record.len() > RECORD_MAX {
            return None;
        }
        if let Some(fields) = record.strip_prefix(self.legacy) {
            return Some((None, fields));
        }
        let payload = record.strip_prefix(self.encoded)?;
        let name = CStr::from_bytes_until_nul(payload).ok()?;
        let codeset = LocaleCodeset::named(name.to_bytes())?;
        Some((Some(codeset), &payload[name.to_bytes_with_nul().len()..]))
    }

    fn write<'a>(
        &self, output: &'a mut [u8], codeset: Option<LocaleCodeset>, fields: &[&[u8]],
    ) -> Option<&'a [u8]> {
        match codeset {
            Some(codeset) => write_parts_with_header(output, &[self.encoded, codeset.name(), b"\0"], fields),
            None => write_parts_with_header(output, &[self.legacy], fields),
        }
    }
}

pub(crate) fn recorded_text_codeset(category: &[u8], bytes: &[u8]) -> Option<LocaleCodeset> {
    let record = match category {
        MESSAGE_CATEGORY => MESSAGE_RECORD,
        NUMERIC_CATEGORY => NUMERIC_RECORD,
        MONETARY_CATEGORY => MONETARY_RECORD,
        _ => return None,
    };
    record.read(bytes)?.0
}

fn valid_text(codeset: LocaleCodeset, text: &CStr) -> bool {
    let mut remaining = text.to_bytes();
    while !remaining.is_empty() {
        let Some((_, width)) = codeset.decode_first(remaining) else {
            return false;
        };
        remaining = &remaining[width..];
    }
    true
}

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
        let (codeset, payload) = MONETARY_RECORD.read(record)?;
        let (settings, mut tail) = payload.split_first_chunk()?;
        let mut strings = [c""; MONETARY_STRINGS.len()];
        for field in &mut strings {
            *field = CStr::from_bytes_until_nul(tail).ok()?;
            tail = &tail[field.to_bytes_with_nul().len()..];
        }
        let money = Self::from_fields(strings, *settings);
        (tail.is_empty() && money.valid() && codeset.is_none_or(|codeset| money.valid_text(codeset))).then_some(money)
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

    fn valid_text(self, codeset: LocaleCodeset) -> bool {
        [self.international, self.currency, self.radix, self.thousands, self.positive, self.negative]
            .into_iter().all(|text| valid_text(codeset, text))
    }

    pub fn write_record<'out>(self, output: &'out mut [u8]) -> Option<&'out [u8]> {
        self.write_variant(None, output)
    }

    pub fn write_encoded_record<'out>(self, codeset: LocaleCodeset, output: &'out mut [u8]) -> Option<&'out [u8]> {
        self.write_variant(Some(codeset), output)
    }

    fn write_variant<'out>(self, codeset: Option<LocaleCodeset>, output: &'out mut [u8]) -> Option<&'out [u8]> {
        if !self.valid() || !codeset.is_none_or(|codeset| self.valid_text(codeset)) {
            return None;
        }
        MONETARY_RECORD.write(output, codeset, &[
            &self.settings, self.international.to_bytes_with_nul(), self.currency.to_bytes_with_nul(),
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
        let (codeset, payload) = MESSAGE_RECORD.read(record)?;
        let yes = CStr::from_bytes_until_nul(payload).ok()?;
        let no = CStr::from_bytes_with_nul(&payload[yes.to_bytes_with_nul().len()..]).ok()?;
        let messages = Messages { yes, no };
        messages.valid(codeset).then_some(messages)
    }

    pub fn write_record<'a>(self, output: &'a mut [u8]) -> Option<&'a [u8]> {
        self.write_variant(None, output)
    }

    pub fn write_encoded_record<'a>(self, codeset: LocaleCodeset, output: &'a mut [u8]) -> Option<&'a [u8]> {
        self.write_variant(Some(codeset), output)
    }

    fn valid(self, codeset: Option<LocaleCodeset>) -> bool {
        !self.yes.is_empty() && !self.no.is_empty()
            && codeset.is_none_or(|codeset| valid_text(codeset, self.yes) && valid_text(codeset, self.no))
    }

    fn write_variant<'a>(self, codeset: Option<LocaleCodeset>, output: &'a mut [u8]) -> Option<&'a [u8]> {
        if !self.valid(codeset) {
            return None;
        }
        MESSAGE_RECORD.write(output, codeset, &[self.yes.to_bytes_with_nul(), self.no.to_bytes_with_nul()])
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
    pub(crate) fn radix_character(self, codeset: Option<LocaleCodeset>) -> Option<char> {
        let bytes = self.radix.to_bytes();
        if let [byte] = bytes {
            if byte.is_ascii() {
                return Some(char::from(*byte));
            }
        }
        let (scalar, width) = codeset?.decode_first(bytes)?;
        (width == bytes.len()).then_some(scalar)
    }

    pub fn from_record(record: &[u8]) -> Option<Numeric<'_>> {
        let (codeset, payload) = NUMERIC_RECORD.read(record)?;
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
        number.valid(codeset).then_some(number)
    }

    fn valid(self, codeset: Option<LocaleCodeset>) -> bool {
        let thousands = self.thousands.to_bytes();
        self.radix_character(codeset).is_some()
            && thousands.len() <= 4
            && thousands.is_empty() == self.separator.is_none()
            && self.separator != Some('\0')
            && self.radix != self.thousands
            && valid_grouping(self.grouping)
            && codeset.zip(self.separator).is_none_or(|(codeset, scalar)| {
                codeset.decode_first(thousands) == Some((scalar, thousands.len()))
            })
    }

    pub fn write_record<'a>(self, output: &'a mut [u8]) -> Option<&'a [u8]> {
        self.write_variant(None, output)
    }

    pub fn write_encoded_record<'a>(self, codeset: LocaleCodeset, output: &'a mut [u8]) -> Option<&'a [u8]> {
        self.write_variant(Some(codeset), output)
    }

    fn write_variant<'a>(self, codeset: Option<LocaleCodeset>, output: &'a mut [u8]) -> Option<&'a [u8]> {
        if !self.valid(codeset) {
            return None;
        }
        let scalar = self.separator.map_or(0, u32::from).to_le_bytes();
        NUMERIC_RECORD.write(output, codeset, &[
            &scalar, self.radix.to_bytes_with_nul(), self.thousands.to_bytes_with_nul(), self.grouping.to_bytes_with_nul(),
        ])
    }
}

fn valid_grouping(grouping: &CStr) -> bool {
    let groups = grouping.to_bytes();
    groups.strip_suffix(&[STOP_GROUPING]).unwrap_or(groups).iter().all(|&group| (1..=126).contains(&group))
}

fn write_parts<'a>(output: &'a mut [u8], parts: &[&[u8]]) -> Option<&'a [u8]> {
    write_parts_with_header(output, &[], parts)
}

fn write_parts_with_header<'a>(output: &'a mut [u8], header: &[&[u8]], fields: &[&[u8]]) -> Option<&'a [u8]> {
    let parts = header.iter().chain(fields);
    let length = parts.clone().try_fold(0usize, |total, part| total.checked_add(part.len()))?;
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
    fn calendar_records_keep_utf8_and_reject_recursive_expansions() {
        let mut fields = posix_time_fields();
        let mut output = [0; 1024];
        fields[0] = c"Már %x %%c";
        fields[1] = c"%Y-%m-%d";
        let record = write_time_record(&fields, LocaleCodeset::UTF8, &mut output).unwrap();
        assert_eq!(read_time_record(record).unwrap().fields, fields);
        assert!(read_time_record(&record[..record.len() - 1]).is_none());
        fields[1] = c"%1c";
        assert!(write_time_record(&fields, LocaleCodeset::UTF8, &mut output).is_none());
        fields[1] = c"%Er";
        fields[3] = c"%EX";
        fields[2] = c"%c";
        assert!(write_time_record(&fields, LocaleCodeset::UTF8, &mut output).is_none());
    }

    #[test]
    fn calendar_records_keep_alternate_digits_and_load_the_previous_version() {
        let mut fields = posix_time_fields();
        let mut output = [0; 1024];
        fields[GREGORIAN_TIME_FIELDS] = c"零;一;二";
        let record = write_time_record(&fields, LocaleCodeset::UTF8, &mut output).unwrap();
        assert_eq!(read_time_record(record).unwrap().fields, fields);

        fields[GREGORIAN_TIME_FIELDS] = c"";
        let current_len = write_time_record(&fields, LocaleCodeset::UTF8, &mut output).unwrap().len();
        let previous_len = current_len - (TIME_FIELDS - GREGORIAN_TIME_FIELDS);
        output[..GREGORIAN_TIME_MAGIC.len()].copy_from_slice(GREGORIAN_TIME_MAGIC);
        assert_eq!(read_time_record(&output[..previous_len]).unwrap().fields, fields);
    }

    #[test]
    fn era_templates_share_calendar_cycle_validation() {
        let mut fields = posix_time_fields();
        let mut output = [0; 1024];
        fields[69] = c"+:1:2020/07/01:+*:Nova:%EC %Ey";
        fields[70] = c"%Ex %EX";
        fields[71] = c"%EY %m/%d";
        fields[72] = c"%H:%M";
        let record = write_time_record(&fields, LocaleCodeset::UTF8, &mut output).unwrap();
        assert_eq!(read_time_record(record).unwrap().fields, fields);
        fields[69] = c"+:1:2020/07/01:+*:Nova:%Ec";
        assert!(write_time_record(&fields, LocaleCodeset::UTF8, &mut output).is_none());
        fields[69] = c"+:1:2020/13/01:+*:Nova:%Ey";
        assert!(write_time_record(&fields, LocaleCodeset::UTF8, &mut output).is_none());
    }

    #[test]
    fn calendar_records_keep_the_codeset_and_reject_unrepresentable_text() {
        let mut fields = posix_time_fields();
        let mut output = [0; 1024];
        let cyrillic = LocaleCodeset::named(b"CP1251").unwrap();
        fields[15] = c"Вт";
        let record = write_time_record(&fields, cyrillic, &mut output).unwrap();
        let decoded = read_time_record(record).unwrap();
        assert_eq!(decoded.codeset.name(), b"WINDOWS-1251");
        assert_eq!(decoded.fields, fields);
        fields[15] = c"火";
        assert!(write_time_record(&fields, cyrillic, &mut output).is_none());
        assert!(LocaleCodeset::named(b"UTF-16LE").is_none());
    }

    #[test]
    fn text_records_keep_the_codeset_and_validate_the_payload() {
        let cp1251 = LocaleCodeset::named(b"CP1251").unwrap();
        let mut bytes = [0; RECORD_MAX];
        let messages = Messages { yes: c"^[\xc4\xe4]", no: c"^[\xcd\xed]" };
        let record = messages.write_encoded_record(cp1251, &mut bytes).unwrap();
        assert_eq!(Messages::from_record(record).unwrap().yes, messages.yes);
        assert_eq!(recorded_text_codeset(MESSAGE_CATEGORY, record).unwrap().name(), cp1251.name());
        assert!(messages.write_encoded_record(LocaleCodeset::UTF8, &mut bytes).is_none());
        assert!(Messages::from_record(b"DCPU32-LOCALE\x02MUNKNOWN\0y\0n\0").is_none());
        assert!(Messages::from_record(b"DCPU32-LOCALE\x02MWINDOWS-1251\0\x98\0n\0").is_none());

        let number = Numeric { radix: c",", thousands: c"\xa0", grouping: c"\x03\xff", separator: Some('\u{a0}') };
        let record = number.write_encoded_record(cp1251, &mut bytes).unwrap();
        assert_eq!(Numeric::from_record(record).unwrap().separator, number.separator);
        assert_eq!(recorded_text_codeset(NUMERIC_CATEGORY, record).unwrap().name(), cp1251.name());
        let mismatched = Numeric { separator: Some(' '), ..number };
        assert!(mismatched.write_encoded_record(cp1251, &mut bytes).is_none());

        let money = Monetary::from_fields([c"RUB ", c"\xf0", c",", c".", c"\x03", c"", c"-"], [u8::MAX; MONETARY_SETTINGS.len()]);
        let record = money.write_encoded_record(cp1251, &mut bytes).unwrap();
        assert_eq!(Monetary::from_record(record).unwrap().currency, money.currency);
        assert_eq!(recorded_text_codeset(MONETARY_CATEGORY, record).unwrap().name(), cp1251.name());
        let record = money.write_record(&mut bytes).unwrap();
        assert_eq!(Monetary::from_record(record).unwrap().currency, money.currency);
        assert!(recorded_text_codeset(MONETARY_CATEGORY, record).is_none());
    }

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
