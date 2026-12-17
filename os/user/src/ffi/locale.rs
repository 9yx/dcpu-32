//! POSIX C locale and locale object adapter.

use core::ffi::{c_char, c_int, CStr};
use core::ptr;
use core::sync::atomic::{AtomicPtr, Ordering};

use crate::encoding::{conversion::LocaleCodeset, Charmap};
use crate::locale_data::{self, Messages, WidthRecord, classes::{Class, ClassRecord}, collation::{BuiltinOrder, CollationRecord, UnicodeOrder}};
use crate::{
    format::{NumericLocale, POSIX_NUMERIC, RUSSIAN_NUMERIC, RUSSIAN_NUMERIC_CP1251,
        RUSSIAN_NUMERIC_CP866, RUSSIAN_NUMERIC_KOI8_R},
    calendar::locale::{POSIX_TIME, RUSSIAN_TIME, TimeLocale}, EINVAL, ENOENT,
};

use crate::monetary::{MonetaryLocale, POSIX_MONETARY, RUSSIAN_MONETARY};

#[cfg(target_arch = "dcpu32")]
use crate::pthread::Mutex;
#[cfg(all(target_arch = "aarch64", target_os = "none"))]
use super::Mutex;
#[cfg_attr(all(target_arch = "aarch64", target_os = "none"), path="locale/installed.rs")]
mod installed;

pub const LC_CTYPE: c_int = 0;
pub const LC_NUMERIC: c_int = 1;
pub const LC_TIME: c_int = 2;
pub const LC_COLLATE: c_int = 3;
pub const LC_MONETARY: c_int = 4;
pub const LC_MESSAGES: c_int = 5;
pub const LC_ALL: c_int = 6;
pub const LC_CTYPE_MASK: c_int = 1 << LC_CTYPE;
pub const LC_NUMERIC_MASK: c_int = 1 << LC_NUMERIC;
pub const LC_TIME_MASK: c_int = 1 << LC_TIME;
pub const LC_COLLATE_MASK: c_int = 1 << LC_COLLATE;
pub const LC_MONETARY_MASK: c_int = 1 << LC_MONETARY;
pub const LC_MESSAGES_MASK: c_int = 1 << LC_MESSAGES;
pub const LC_ALL_MASK: c_int = (1 << LC_ALL) - 1;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Locale {
    categories: [Builtin; LC_MESSAGES as usize],
    collation: Option<(MessageName, &'static CollationProfile)>,
    ctype: Option<(MessageName, &'static CtypeProfile)>,
    messages: MessageName,
    message_patterns: Messages<'static>,
    numeric: Option<(MessageName, &'static NumericLocale)>,
    monetary: Option<(MessageName, &'static installed::MonetaryProfile)>,
    time: Option<(MessageName, &'static TimeLocale)>,
    conventions: Lconv,
    composite: [u8; COMPOSITE_CAPACITY],
}

pub const LC_GLOBAL_LOCALE: *mut Locale = ptr::without_provenance_mut(usize::MAX);

pub(super) struct CtypeProfile {
    pub charmap: Charmap,
    pub charmap_source: Option<&'static CStr>,
    pub widths: Option<WidthRecord<'static>>,
    pub classes: Option<ClassRecord<'static>>,
}

static BUILTIN_CTYPE: [CtypeProfile; Charmap::ALL.len()] = {
    let mut profiles = [const { CtypeProfile { charmap: Charmap::Latin1, charmap_source: None, widths: None, classes: None } }; Charmap::ALL.len()];
    let mut index = 0;
    while index < profiles.len() {
        profiles[index].charmap = Charmap::ALL[index];
        index += 1;
    }
    profiles
};

#[derive(Clone, Copy)]
enum Builtin {
    Posix,
    Utf8,
    Unicode,
    Ascii,
    Russian,
    Cyrillic(Charmap),
}

const RUSSIAN_CODEPAGES: [Charmap; 4] = [Charmap::Windows1251, Charmap::Koi8R, Charmap::Cp866, Charmap::Iso8859_5];

impl Builtin {
    const ALL: [Self; 5] = [Self::Posix, Self::Utf8, Self::Unicode, Self::Ascii, Self::Russian];

    fn named(name: &[u8]) -> Option<Self> {
        match name {
            b"POSIX" => Some(Self::Posix),
            b"C.utf8" => Some(Self::Utf8),
            b"ru_RU.utf8" => Some(Self::Russian),
            _ => Self::ALL.into_iter().find(|locale| locale.name().to_bytes() == name),
        }
    }

    fn name(self) -> &'static CStr {
        match self {
            Self::Posix => c"C",
            Self::Utf8 => c"C.UTF-8",
            Self::Unicode => c"C.UTF-8@unicode",
            Self::Ascii => c"C.ASCII",
            Self::Russian => c"ru_RU.UTF-8",
            Self::Cyrillic(Charmap::Windows1251) => c"ru_RU.CP1251",
            Self::Cyrillic(Charmap::Koi8R) => c"ru_RU.KOI8-R",
            Self::Cyrillic(Charmap::Cp866) => c"ru_RU.CP866",
            Self::Cyrillic(Charmap::Iso8859_5) => c"ru_RU.ISO-8859-5",
            Self::Cyrillic(_) => unreachable!(),
        }
    }

    fn charmap(self) -> Charmap {
        match self {
            Self::Posix => Charmap::Latin1,
            Self::Ascii => Charmap::Ascii,
            Self::Utf8 | Self::Unicode | Self::Russian => Charmap::Utf8,
            Self::Cyrillic(charmap) => charmap,
        }
    }

    fn named_with_codepage(name: &[u8]) -> Option<Self> {
        Self::named(name).or_else(|| {
            RUSSIAN_CODEPAGES
                .into_iter().map(Self::Cyrillic)
                .find(|locale| locale.name().to_bytes().eq_ignore_ascii_case(name))
        })
    }
}

pub(super) fn named_ctype_at(name: &[u8], path: &[u8]) -> Result<&'static CtypeProfile, u32> {
    if let Some(builtin) = Builtin::named_with_codepage(name) {
        return Ok(&BUILTIN_CTYPE[builtin.charmap() as usize]);
    }
    let name = MessageName::new(name).ok_or(ENOENT)?;
    installed::ctype_at(name.bytes(), Some(path))
}

/// Locale names available for all standard categories, including the POSIX alias.
/// Visit installed locale names with at least one usable category.
pub fn visit_installed_locale_names(search: &[u8], visit: impl FnMut(&[u8])) -> Result<(), u32> {
    installed::visit_names(search, visit)
}

pub fn builtin_locale_names() -> impl Iterator<Item = &'static CStr> {
    [Builtin::Posix.name(), Builtin::Ascii.name(), Builtin::Utf8.name(), Builtin::Unicode.name(), c"POSIX", Builtin::Russian.name()].into_iter()
        .chain(RUSSIAN_CODEPAGES.into_iter().map(|charmap| Builtin::Cyrillic(charmap).name()))
}

/// Serialize a built-in category and report the codeset used in the record.
pub fn write_builtin_locale_category<'a>(
    name: &[u8], category: &[u8], output: &'a mut [u8],
) -> Result<Option<(&'a [u8], crate::encoding::conversion::LocaleCodeset)>, u32> {
    if category == locale_data::CTYPE_CATEGORY {
        let Some(builtin) = Builtin::named_with_codepage(name) else { return Ok(None) };
        let codeset = LocaleCodeset::for_charmap(builtin.charmap());
        return locale_data::classes::write_builtin_ctype_record(codeset, output)
            .map(|record| Some((record, codeset))).ok_or(crate::E2BIG);
    }
    if category == locale_data::NUMERIC_CATEGORY {
        let Some(builtin) = Builtin::named_with_codepage(name) else { return Ok(None) };
        let codeset = if matches!(builtin, Builtin::Cyrillic(_)) {
            LocaleCodeset::for_charmap(builtin.charmap())
        } else {
            LocaleCodeset::UTF8
        };
        let &NumericLocale { radix, thousands, grouping, separator, .. } = builtin_numeric(builtin);
        let record = locale_data::Numeric { radix, thousands, grouping, separator };
        return record.write_encoded_record(codeset, output)
            .map(|record| Some((record, codeset))).ok_or(crate::E2BIG);
    }
    if category == locale_data::collation::COLLATE_CATEGORY {
        let Some(builtin) = Builtin::named_with_codepage(name) else { return Ok(None) };
        let order = builtin_order(builtin);
        return locale_data::collation::write_builtin_record(order, output)
            .map(|record| Some((record, order.codeset()))).ok_or(crate::E2BIG);
    }
    if category == locale_data::TIME_CATEGORY {
        let Some(builtin) = Builtin::named_with_codepage(name) else { return Ok(None) };
        let (locale, codeset) = match builtin {
            Builtin::Russian => (&RUSSIAN_TIME, LocaleCodeset::UTF8),
            Builtin::Cyrillic(charmap) => (&RUSSIAN_TIME, LocaleCodeset::for_charmap(charmap)),
            _ => (&POSIX_TIME, LocaleCodeset::UTF8),
        };
        return locale_data::write_time_record(&locale_data::time_fields(locale), codeset, output)
            .map(|record| Some((record, codeset))).ok_or(crate::E2BIG);
    }
    let Some(builtin) = Builtin::named_with_codepage(name) else { return Ok(None) };
    let codeset = match builtin {
        Builtin::Cyrillic(charmap) => LocaleCodeset::for_charmap(charmap),
        _ => LocaleCodeset::UTF8,
    };
    let record = match category {
        locale_data::MESSAGE_CATEGORY => builtin_messages(name).write_encoded_record(codeset, output),
        locale_data::MONETARY_CATEGORY => builtin_monetary(builtin).write_encoded_record(codeset, output),
        _ => return Ok(None),
    };
    record.map(|record| Some((record, codeset))).ok_or(crate::E2BIG)
}

fn builtin_messages(name: &[u8]) -> Messages<'static> {
    let (yes, no) = match Builtin::named_with_codepage(name) {
        Some(Builtin::Russian) => (c"^[+1yYДд]", c"^[-0nNНн]"),
        Some(Builtin::Cyrillic(Charmap::Windows1251)) => (c"^[+1yY\xc4\xe4]", c"^[-0nN\xcd\xed]"),
        Some(Builtin::Cyrillic(Charmap::Koi8R)) => (c"^[+1yY\xe4\xc4]", c"^[-0nN\xee\xce]"),
        Some(Builtin::Cyrillic(Charmap::Cp866)) => (c"^[+1yY\x84\xa4]", c"^[-0nN\x8d\xad]"),
        Some(Builtin::Cyrillic(Charmap::Iso8859_5)) => (c"^[+1yY\xb4\xd4]", c"^[-0nN\xbd\xdd]"),
        _ => return Messages::POSIX,
    };
    Messages { yes, no }
}

fn builtin_monetary(builtin: Builtin) -> MonetaryLocale {
    // The four legacy code pages can spell «руб.» but cannot encode U+20BD.
    let currency = match builtin {
        Builtin::Russian => return RUSSIAN_MONETARY,
        Builtin::Cyrillic(Charmap::Windows1251) => c"\xf0\xf3\xe1.",
        Builtin::Cyrillic(Charmap::Koi8R) => c"\xd2\xd5\xc2.",
        Builtin::Cyrillic(Charmap::Cp866) => c"\xe0\xe3\xa1.",
        Builtin::Cyrillic(Charmap::Iso8859_5) => c"\xe0\xe3\xd1.",
        _ => return POSIX_MONETARY,
    };
    MonetaryLocale { currency, thousands: builtin_numeric(builtin).thousands, ..RUSSIAN_MONETARY }
}

/// Charmaps available in the built-in LC_CTYPE profiles.
pub fn builtin_charmap_names() -> impl Iterator<Item = &'static CStr> {
    Charmap::ALL.into_iter().map(Charmap::name)
}

const EMPTY: *mut c_char = c"".as_ptr().cast_mut();
const LOCALE_ENV: [&CStr; LC_ALL as usize] = [c"LC_CTYPE", c"LC_NUMERIC", c"LC_TIME",
    c"LC_COLLATE", c"LC_MONETARY", c"LC_MESSAGES"];

#[derive(Clone, Copy)]
#[repr(C)]
pub struct Lconv {
    pub decimal_point: *mut c_char,
    pub thousands_sep: *mut c_char,
    pub grouping: *mut c_char,
    pub int_curr_symbol: *mut c_char,
    pub currency_symbol: *mut c_char,
    pub mon_decimal_point: *mut c_char,
    pub mon_thousands_sep: *mut c_char,
    pub mon_grouping: *mut c_char,
    pub positive_sign: *mut c_char,
    pub negative_sign: *mut c_char,
    pub int_frac_digits: c_char,
    pub frac_digits: c_char,
    pub p_cs_precedes: c_char,
    pub p_sep_by_space: c_char,
    pub n_cs_precedes: c_char,
    pub n_sep_by_space: c_char,
    pub p_sign_posn: c_char,
    pub n_sign_posn: c_char,
    pub int_p_cs_precedes: c_char,
    pub int_p_sep_by_space: c_char,
    pub int_n_cs_precedes: c_char,
    pub int_n_sep_by_space: c_char,
    pub int_p_sign_posn: c_char,
    pub int_n_sign_posn: c_char,
}

const POSIX_CONVENTIONS: Lconv = Lconv {
    decimal_point: POSIX_NUMERIC.radix.as_ptr().cast_mut(),
    thousands_sep: EMPTY,
    grouping: EMPTY,
    int_curr_symbol: EMPTY,
    currency_symbol: EMPTY,
    mon_decimal_point: EMPTY,
    mon_thousands_sep: EMPTY,
    mon_grouping: EMPTY,
    positive_sign: EMPTY,
    negative_sign: EMPTY,
    int_frac_digits: c_char::MAX,
    frac_digits: c_char::MAX,
    p_cs_precedes: c_char::MAX,
    p_sep_by_space: c_char::MAX,
    n_cs_precedes: c_char::MAX,
    n_sep_by_space: c_char::MAX,
    p_sign_posn: c_char::MAX,
    n_sign_posn: c_char::MAX,
    int_p_cs_precedes: c_char::MAX,
    int_p_sep_by_space: c_char::MAX,
    int_n_cs_precedes: c_char::MAX,
    int_n_sep_by_space: c_char::MAX,
    int_p_sign_posn: c_char::MAX,
    int_n_sign_posn: c_char::MAX,
};

const fn numeric_conventions(number: &NumericLocale, conventions: Lconv) -> Lconv {
    Lconv {
        decimal_point: number.radix.as_ptr().cast_mut(),
        thousands_sep: number.thousands.as_ptr().cast_mut(),
        grouping: number.grouping.as_ptr().cast_mut(),
        ..conventions
    }
}

fn monetary_conventions(money: &MonetaryLocale, grouping: &CStr, conventions: Lconv) -> Lconv {
    let setting = |index: usize| match money.settings[index] {
        u8::MAX => c_char::MAX,
        value => value as c_char,
    };
    Lconv {
        int_curr_symbol: money.international.as_ptr().cast_mut(),
        currency_symbol: money.currency.as_ptr().cast_mut(),
        mon_decimal_point: money.radix.as_ptr().cast_mut(),
        mon_thousands_sep: money.thousands.as_ptr().cast_mut(),
        mon_grouping: grouping.as_ptr().cast_mut(),
        positive_sign: money.positive.as_ptr().cast_mut(),
        negative_sign: money.negative.as_ptr().cast_mut(),
        int_frac_digits: setting(0),
        frac_digits: setting(1),
        p_cs_precedes: setting(2),
        p_sep_by_space: setting(3),
        p_sign_posn: setting(4),
        n_cs_precedes: setting(5),
        n_sep_by_space: setting(6),
        n_sign_posn: setting(7),
        int_p_cs_precedes: setting(8),
        int_p_sep_by_space: setting(9),
        int_p_sign_posn: setting(10),
        int_n_cs_precedes: setting(11),
        int_n_sep_by_space: setting(12),
        int_n_sign_posn: setting(13),
        ..conventions
    }
}

fn category_mask(category: c_int) -> Option<c_int> {
    match category {
        LC_ALL => Some(LC_ALL_MASK),
        LC_CTYPE..=LC_MESSAGES => Some(1 << category),
        _ => None,
    }
}

const MESSAGE_LIMIT: usize = locale_data::NAME_CAPACITY;
const COMPOSITE_CAPACITY: usize = LOCALE_ENV.len() * (12 + MESSAGE_LIMIT + 2);

#[derive(Clone, Copy)]
#[repr(transparent)]
pub(super) struct MessageName {
    bytes: [u8; MESSAGE_LIMIT],
}

impl MessageName {
    const C: Self = {
        let mut bytes = [0; MESSAGE_LIMIT];
        bytes[0] = b'C';
        Self { bytes }
    };

    pub(super) fn new(name: &[u8]) -> Option<Self> {
        if matches!(name, b"C" | b"POSIX") {
            return Some(Self::C);
        }
        if !locale_data::valid_name(name) {
            return None;
        }
        let name = Builtin::named(name).map_or(name, |builtin| builtin.name().to_bytes());
        let mut bytes = [0; MESSAGE_LIMIT];
        bytes[..name.len()].copy_from_slice(name);
        Some(Self { bytes })
    }

    pub(super) fn bytes(&self) -> &[u8] {
        let end = self.bytes.iter().position(|&byte| byte == 0).unwrap();
        &self.bytes[..end]
    }
}

static LOCALE_LOCK: Mutex = Mutex::new();
static mut GLOBAL: Locale = Locale::POSIX;
static GLOBAL_CTYPE: AtomicPtr<CtypeProfile> = AtomicPtr::new(ptr::addr_of!(BUILTIN_CTYPE[0]).cast_mut());
static GLOBAL_TIME: AtomicPtr<TimeLocale> = AtomicPtr::new(ptr::addr_of!(POSIX_TIME).cast_mut());
static GLOBAL_NUMERIC: AtomicPtr<NumericLocale> = AtomicPtr::new(ptr::addr_of!(POSIX_NUMERIC).cast_mut());
static GLOBAL_MONETARY: AtomicPtr<MonetaryLocale> = AtomicPtr::new(ptr::addr_of!(POSIX_MONETARY).cast_mut());
pub enum CollationProfile {
    Byte,
    Unicode(UnicodeOrder, LocaleCodeset),
    Installed(CollationRecord<'static>),
}

impl CollationProfile {
    /// Resolve the weights used in POSIX bracket expressions.
    pub fn pattern_record(&self) -> Option<CollationRecord<'static>> {
        match self {
            Self::Byte => None,
            Self::Unicode(_, codeset) => installed::primary_equivalences(*codeset),
            Self::Installed(record) => Some(*record),
        }
    }
}

static BYTE_COLLATION: CollationProfile = CollationProfile::Byte;
static RUSSIAN_COLLATION: CollationProfile = CollationProfile::Unicode(UnicodeOrder::Russian, LocaleCodeset::UTF8);
static RUSSIAN_CP1251_COLLATION: CollationProfile =
    CollationProfile::Unicode(UnicodeOrder::Russian, LocaleCodeset::for_charmap(Charmap::Windows1251));
static RUSSIAN_KOI8_R_COLLATION: CollationProfile =
    CollationProfile::Unicode(UnicodeOrder::Russian, LocaleCodeset::for_charmap(Charmap::Koi8R));
static RUSSIAN_CP866_COLLATION: CollationProfile =
    CollationProfile::Unicode(UnicodeOrder::Russian, LocaleCodeset::for_charmap(Charmap::Cp866));
static RUSSIAN_ISO8859_5_COLLATION: CollationProfile =
    CollationProfile::Unicode(UnicodeOrder::Russian, LocaleCodeset::for_charmap(Charmap::Iso8859_5));
static ROOT_COLLATION: CollationProfile = CollationProfile::Unicode(UnicodeOrder::Root, LocaleCodeset::UTF8);
static GLOBAL_COLLATION: AtomicPtr<CollationProfile> = AtomicPtr::new(ptr::addr_of!(BYTE_COLLATION).cast_mut());

impl Locale {
    const POSIX: Self = Self {
        categories: [Builtin::Posix; LC_MESSAGES as usize],
        collation: None,
        ctype: None,
        messages: MessageName::C,
        message_patterns: Messages::POSIX,
        numeric: None,
        monetary: None,
        time: None,
        conventions: POSIX_CONVENTIONS,
        composite: [0; COMPOSITE_CAPACITY],
    };

    fn name(&self, category: usize) -> &CStr {
        match category {
            category if category == LC_ALL as usize => {
                let first = self.name(LC_CTYPE as usize);
                if (0..self.categories.len()).all(|index| self.name(index) == first)
                    && self.messages.bytes() == first.to_bytes()
                {
                    first
                } else {
                    CStr::from_bytes_until_nul(&self.composite).unwrap()
                }
            }
            category if category == LC_MESSAGES as usize => {
                CStr::from_bytes_until_nul(&self.messages.bytes).unwrap()
            }
            category if category == LC_CTYPE as usize => self.ctype.as_ref()
                .map_or_else(|| self.categories[category].name(), |(name, _)| {
                    CStr::from_bytes_until_nul(&name.bytes).unwrap()
                }),
            category if category == LC_NUMERIC as usize => self.numeric.as_ref()
                .map_or_else(|| self.categories[category].name(), |(name, _)| {
                    CStr::from_bytes_until_nul(&name.bytes).unwrap()
                }),
            category if category == LC_MONETARY as usize => self.monetary.as_ref()
                .map_or_else(|| self.categories[category].name(), |(name, _)| {
                    CStr::from_bytes_until_nul(&name.bytes).unwrap()
                }),
            category if category == LC_COLLATE as usize => self.collation.as_ref()
                .map_or_else(|| self.categories[category].name(), |(name, _)| {
                    CStr::from_bytes_until_nul(&name.bytes).unwrap()
                }),
            category if category == LC_TIME as usize => self.time.as_ref()
                .map_or_else(|| self.categories[category].name(), |(name, _)| {
                    CStr::from_bytes_until_nul(&name.bytes).unwrap()
                }),
            category => self.categories[category].name(),
        }
    }

    fn select(&mut self, index: usize, name: &[u8]) -> Result<(), u32> {
        if index == LC_MESSAGES as usize {
            let name = MessageName::new(name).ok_or(ENOENT)?;
            self.message_patterns = installed::messages(name.bytes())?;
            self.messages = name;
        } else if index == LC_CTYPE as usize {
            self.select_ctype(name)?;
        } else if index == LC_NUMERIC as usize {
            self.select_numeric(name)?;
        } else if index == LC_MONETARY as usize {
            if let Some(builtin) = Builtin::named(name) {
                self.categories[index] = builtin;
                self.monetary = None;
            } else {
                let name = MessageName::new(name).ok_or(ENOENT)?;
                let profile = match installed::monetary(name.bytes()) {
                    Ok(profile) => profile,
                    Err(ENOENT) => installed::builtin_monetary(name.bytes())?,
                    Err(error) => return Err(error),
                };
                self.monetary = Some((name, profile));
            }
        } else if index == LC_TIME as usize {
            if let Some(builtin) = Builtin::named(name) {
                self.categories[index] = builtin;
                self.time = None;
            } else {
                let name = MessageName::new(name).ok_or(ENOENT)?;
                let profile = match installed::time(name.bytes()) {
                    Ok(profile) => profile,
                    Err(ENOENT) => installed::builtin_time(name.bytes())?,
                    Err(error) => return Err(error),
                };
                self.time = Some((name, profile));
            }
        } else {
            self.select_collation(name, None)?;
        }
        Ok(())
    }

    fn select_ctype(&mut self, name: &[u8]) -> Result<(), u32> {
        if let Some(builtin) = Builtin::named_with_codepage(name) {
            self.categories[LC_CTYPE as usize] = builtin;
            self.ctype = None;
        } else {
            let name = MessageName::new(name).ok_or(ENOENT)?;
            self.ctype = Some((name, installed::ctype(name.bytes())?));
        }
        Ok(())
    }

    fn select_numeric(&mut self, name: &[u8]) -> Result<(), u32> {
        let builtin = if let Some(builtin) = Builtin::named(name) {
            builtin
        } else {
            match installed_numeric(name) {
                Ok(profile) => {
                    self.numeric = Some(profile);
                    return Ok(());
                }
                Err(ENOENT) => Builtin::named_with_codepage(name).ok_or(ENOENT)?,
                Err(error) => return Err(error),
            }
        };
        self.categories[LC_NUMERIC as usize] = builtin;
        self.numeric = None;
        Ok(())
    }

    fn select_collation(&mut self, name: &[u8], path: Option<&[u8]>) -> Result<(), u32> {
        let builtin = if let Some(builtin) = Builtin::named(name) {
            builtin
        } else {
            let key = MessageName::new(name).ok_or(ENOENT)?;
            match installed::collation_at(key.bytes(), path) {
                Ok(profile) => {
                    self.collation = Some((key, profile));
                    return Ok(());
                }
                Err(ENOENT) => Builtin::named_with_codepage(name).ok_or(ENOENT)?,
                Err(error) => return Err(error),
            }
        };
        self.categories[LC_COLLATE as usize] = builtin;
        self.collation = None;
        Ok(())
    }

    fn collation(&self) -> &'static CollationProfile {
        self.collation.map_or_else(|| builtin_collation(self.categories[LC_COLLATE as usize]), |(_, profile)| profile)
    }

    fn ctype(&self) -> &'static CtypeProfile {
        self.ctype.map_or_else(|| &BUILTIN_CTYPE[self.categories[LC_CTYPE as usize].charmap() as usize], |(_, profile)| profile)
    }

    fn numeric(&self) -> &'static NumericLocale {
        self.numeric.map_or_else(|| builtin_numeric(self.categories[LC_NUMERIC as usize]), |(_, profile)| profile)
    }

    fn monetary(&self) -> &'static MonetaryLocale {
        if let Some((_, profile)) = self.monetary {
            &profile.data
        } else if matches!(self.categories[LC_MONETARY as usize], Builtin::Russian) {
            &RUSSIAN_MONETARY
        } else {
            &POSIX_MONETARY
        }
    }

    fn time(&self) -> &'static TimeLocale {
        if let Some((_, profile)) = self.time {
            profile
        } else if matches!(self.categories[LC_TIME as usize], Builtin::Russian) {
            &RUSSIAN_TIME
        } else {
            &POSIX_TIME
        }
    }

    fn summarize_name(&mut self) {
        let mut composite = [0; COMPOSITE_CAPACITY];
        let mut cursor = 0;
        for (index, variable) in LOCALE_ENV.iter().enumerate() {
            let separator = if index == 0 { b"".as_slice() } else { b";" };
            for value in [separator, variable.to_bytes(), b"=", self.name(index).to_bytes()] {
                composite[cursor..cursor + value.len()].copy_from_slice(value);
                cursor += value.len();
            }
        }
        self.composite = composite;
    }

    fn summarize(&mut self) {
        self.summarize_name();
        let money = self.monetary();
        let grouping = self.monetary.map_or(money.grouping, |(_, profile)| profile.grouping);
        self.conventions = monetary_conventions(money, grouping, numeric_conventions(self.numeric(), POSIX_CONVENTIONS));
    }
}

pub(crate) fn reset_lock_in_child() {
    LOCALE_LOCK.reset_in_child();
    installed::reset_lock_in_child();
}

unsafe fn environment_value<'a>(name: &CStr) -> Option<&'a CStr> {
    let value = unsafe { super::getenv(name.as_ptr()) };
    if value.is_null() {
        return None;
    }
    Some(unsafe { CStr::from_ptr(value) })
}

/// Resolve a category using the caller's environment source, ignoring empty values.
pub fn locale_name_from_environment<'a>(
    category: c_int, mut lookup: impl FnMut(&CStr) -> Option<&'a CStr>,
) -> Option<&'a CStr> {
    let category = *LOCALE_ENV.get(usize::try_from(category).ok()?)?;
    Some([c"LC_ALL", category, c"LANG"].into_iter()
        .find_map(|name| lookup(name).filter(|value| !value.is_empty()))
        .unwrap_or(c"C"))
}

/// Load LC_CTYPE at utility startup without linking the other category loaders.
///
/// # Safety
/// The process environment must contain readable C strings.
pub unsafe fn select_environment_ctype() -> Result<(), u32> {
    LOCALE_LOCK.lock()?;
    let result = (|| {
        let name = locale_name_from_environment(LC_CTYPE, |key| unsafe { environment_value(key) })
            .ok_or(EINVAL)?;
        let mut locale = unsafe { GLOBAL };
        locale.select_ctype(name.to_bytes())?;
        locale.summarize_name();
        unsafe { GLOBAL = locale };
        GLOBAL_CTYPE.store(ptr::from_ref(locale.ctype()).cast_mut(), Ordering::Release);
        Ok(())
    })();
    result.and(LOCALE_LOCK.unlock())
}

unsafe fn selected(mask: c_int, name: &CStr, mut locale: Locale) -> Result<Locale, u32> {
    let name = name.to_bytes();
    if mask == LC_ALL_MASK && name.starts_with(b"LC_CTYPE=") {
        let mut entries = name.split(|&byte| byte == b';');
        for (index, variable) in LOCALE_ENV.iter().enumerate() {
            let value = entries.next().and_then(|entry| entry.strip_prefix(variable.to_bytes()))
                .and_then(|value| value.strip_prefix(b"=")).ok_or(EINVAL)?;
            locale.select(index, value)?;
        }
        if entries.next().is_some() { return Err(EINVAL); }
        locale.summarize();
        return Ok(locale);
    }
    for index in 0..LOCALE_ENV.len() {
        if mask & (1 << index) == 0 {
            continue;
        }
        let value = if name.is_empty() {
            locale_name_from_environment(index as c_int, |variable| unsafe { environment_value(variable) }).ok_or(EINVAL)?
                .to_bytes()
        } else {
            name
        };
        locale.select(index, value)?;
    }
    locale.summarize();
    Ok(locale)
}

unsafe fn snapshot(locale: *mut Locale) -> Option<Locale> {
    if !locale.is_null() && locale != LC_GLOBAL_LOCALE {
        return Some(unsafe { *locale });
    }
    LOCALE_LOCK.lock().ok()?;
    let result = unsafe { GLOBAL };
    let _ = LOCALE_LOCK.unlock();
    Some(result)
}

pub(super) unsafe fn message_locale(locale: *mut Locale) -> Option<MessageName> {
    unsafe { snapshot(locale) }.map(|locale| locale.messages)
}

pub(super) unsafe fn message_settings(locale: *mut Locale) -> Option<(MessageName, Charmap)> {
    if !locale.is_null() && locale != LC_GLOBAL_LOCALE {
        let locale = unsafe { &*locale };
        return Some((locale.messages, locale.ctype().charmap));
    }
    LOCALE_LOCK.lock().ok()?;
    let locale = unsafe { &*(&raw const GLOBAL) };
    let settings = (locale.messages, locale.ctype().charmap);
    let _ = LOCALE_LOCK.unlock();
    Some(settings)
}

pub(super) unsafe fn message_patterns(locale: *mut Locale) -> Messages<'static> {
    unsafe { snapshot(locale) }.map_or(Messages::POSIX, |locale| locale.message_patterns)
}

pub(super) unsafe fn locale_charmap(locale: *mut Locale) -> Charmap {
    unsafe { ctype_for(locale) }.charmap
}

pub(super) unsafe fn ctype_for(locale: *mut Locale) -> &'static CtypeProfile {
    if locale.is_null() || locale == LC_GLOBAL_LOCALE {
        unsafe { &*GLOBAL_CTYPE.load(Ordering::Acquire) }
    } else {
        unsafe { (&*locale).ctype() }
    }
}

pub(super) fn ctype_profile() -> &'static CtypeProfile {
    unsafe { ctype_for(uselocale(ptr::null_mut())) }
}

/// The LC_CTYPE source charmap name, or the codeset when no name was recorded.
pub fn active_charmap_name() -> &'static CStr {
    let profile = ctype_profile();
    profile.charmap_source.unwrap_or_else(|| profile.charmap.name())
}

pub(super) fn columns() -> impl Fn(u32) -> c_int {
    let profile = ctype_profile();
    move |wc| {
        if let Some(classes) = profile.classes {
            if wc == 0 { return 0; }
            if !classes.contains(wc, Class::Print) { return -1; }
            return profile.widths.map_or(1, |table| table.columns(wc));
        }
        let width = super::wctype::width(wc, profile.charmap.unicode(wc));
        if width < 0 || wc == 0 { width } else { profile.widths.map_or(width, |table| table.columns(wc)) }
    }
}

pub(super) unsafe fn time_locale_for(locale: *mut Locale) -> &'static TimeLocale {
    if locale.is_null() || locale == LC_GLOBAL_LOCALE {
        unsafe { &*GLOBAL_TIME.load(Ordering::Acquire) }
    } else {
        unsafe { (&*locale).time() }
    }
}

pub fn time_locale() -> &'static TimeLocale {
    unsafe { time_locale_for(uselocale(ptr::null_mut())) }
}

pub(super) unsafe fn numeric_locale_for(locale: *mut Locale) -> &'static NumericLocale {
    if locale.is_null() || locale == LC_GLOBAL_LOCALE {
        unsafe { &*GLOBAL_NUMERIC.load(Ordering::Acquire) }
    } else {
        unsafe { (&*locale).numeric() }
    }
}

pub(super) fn numeric_locale() -> &'static NumericLocale {
    unsafe { numeric_locale_for(uselocale(ptr::null_mut())) }
}

pub(super) unsafe fn monetary_locale_for(locale: *mut Locale) -> &'static MonetaryLocale {
    if locale.is_null() || locale == LC_GLOBAL_LOCALE {
        unsafe { &*GLOBAL_MONETARY.load(Ordering::Acquire) }
    } else {
        unsafe { (&*locale).monetary() }
    }
}

pub(super) fn monetary_locale() -> &'static MonetaryLocale {
    unsafe { monetary_locale_for(uselocale(ptr::null_mut())) }
}

pub(super) unsafe fn currency_string(locale: *mut Locale) -> &'static CStr {
    let Some(locale) = (unsafe { snapshot(locale) }) else { return c"" };
    if let Some((_, profile)) = locale.monetary {
        profile.currency_string
    } else if matches!(locale.categories[LC_MONETARY as usize], Builtin::Russian) {
        c"+₽"
    } else {
        c""
    }
}

/// # Safety
/// An explicit handle must be a live locale. A null handle selects the current thread locale.
pub unsafe fn collation_profile(locale: *mut Locale) -> &'static CollationProfile {
    let locale = if locale.is_null() {
        unsafe { uselocale(ptr::null_mut()) }
    } else {
        locale
    };
    if locale.is_null() || locale == LC_GLOBAL_LOCALE {
        unsafe { &*GLOBAL_COLLATION.load(Ordering::Acquire) }
    } else {
        unsafe { (*locale).collation() }
    }
}

/// # Safety
/// An explicit handle must be a live locale. A null handle selects the current thread locale.
pub unsafe fn uses_russian_collation(locale: *mut Locale) -> bool {
    matches!(unsafe { collation_profile(locale) }, CollationProfile::Unicode(UnicodeOrder::Russian, _))
}

fn builtin_order(builtin: Builtin) -> BuiltinOrder {
    match builtin_collation(builtin) {
        CollationProfile::Unicode(order, codeset) => BuiltinOrder::Unicode(*order, *codeset),
        CollationProfile::Byte => BuiltinOrder::Byte,
        CollationProfile::Installed(_) => unreachable!(),
    }
}

fn builtin_collation(builtin: Builtin) -> &'static CollationProfile {
    match builtin {
        Builtin::Russian => &RUSSIAN_COLLATION,
        Builtin::Cyrillic(Charmap::Windows1251) => &RUSSIAN_CP1251_COLLATION,
        Builtin::Cyrillic(Charmap::Koi8R) => &RUSSIAN_KOI8_R_COLLATION,
        Builtin::Cyrillic(Charmap::Cp866) => &RUSSIAN_CP866_COLLATION,
        Builtin::Cyrillic(Charmap::Iso8859_5) => &RUSSIAN_ISO8859_5_COLLATION,
        Builtin::Unicode => &ROOT_COLLATION,
        _ => &BYTE_COLLATION,
    }
}

/// A checked installed category, with its codeset if the bytes depend on one.
pub struct InstalledLocaleRecord {
    pub bytes: &'static [u8],
    pub codeset: Option<crate::encoding::conversion::LocaleCodeset>,
}

/// Read a compiled category and resolve its codeset through the locale search path.
pub fn installed_locale_record(
    name: &[u8], category: &[u8], search: &[u8],
) -> Result<Option<InstalledLocaleRecord>, u32> {
    if !locale_data::valid_name(name) {
        return Err(EINVAL);
    }
    let category = match category {
        locale_data::CTYPE_CATEGORY | locale_data::collation::COLLATE_CATEGORY | locale_data::TIME_CATEGORY
        | locale_data::MESSAGE_CATEGORY | locale_data::NUMERIC_CATEGORY | locale_data::MONETARY_CATEGORY => category,
        _ => return Err(EINVAL),
    };
    installed::record_for_copy(name, category, search)
}

/// Read a compiled category whose byte representation matches the selected charmap.
pub fn copy_installed_locale_record(
    name: &[u8], category: &[u8], search: &[u8], codeset: crate::encoding::conversion::LocaleCodeset,
) -> Result<Option<&'static [u8]>, u32> {
    let Some(record) = installed_locale_record(name, category, search)? else {
        return Ok(None);
    };
    if record.codeset.is_some_and(|source| source.name() != codeset.name()) {
        return Err(EINVAL);
    }
    Ok(Some(record.bytes))
}

pub fn named_collation(name: &CStr) -> Result<&'static CollationProfile, u32> {
    collation_named(name.to_bytes(), None)
}

fn builtin_numeric(builtin: Builtin) -> &'static NumericLocale {
    match builtin {
        Builtin::Russian => &RUSSIAN_NUMERIC,
        Builtin::Cyrillic(Charmap::Windows1251 | Charmap::Iso8859_5) => &RUSSIAN_NUMERIC_CP1251,
        Builtin::Cyrillic(Charmap::Koi8R) => &RUSSIAN_NUMERIC_KOI8_R,
        Builtin::Cyrillic(Charmap::Cp866) => &RUSSIAN_NUMERIC_CP866,
        _ => &POSIX_NUMERIC,
    }
}

fn installed_numeric(name: &[u8]) -> Result<(MessageName, &'static NumericLocale), u32> {
    let name = MessageName::new(name).ok_or(ENOENT)?;
    Ok((name, installed::numeric(name.bytes())?))
}

/// Read the radix and thousands separator without changing another locale category.
pub fn named_numeric_symbols(name: &CStr) -> Result<(&'static [u8], &'static [u8]), u32> {
    let mut locale = Locale::POSIX;
    locale.select_numeric(name.to_bytes())?;
    let numeric = locale.numeric();
    Ok((numeric.radix.to_bytes(), numeric.thousands.to_bytes()))
}

/// Resolve a category using a caller-supplied LOCPATH.
pub fn named_collation_at(name: &[u8], locale_path: &[u8]) -> Result<&'static CollationProfile, u32> {
    collation_named(name, Some(locale_path))
}

fn collation_named(name: &[u8], locale_path: Option<&[u8]>) -> Result<&'static CollationProfile, u32> {
    let mut locale = Locale::POSIX;
    locale.select_collation(name, locale_path)?;
    Ok(locale.collation())
}

pub fn russian_collation_name(name: &CStr) -> bool {
    matches!(Builtin::named_with_codepage(name.to_bytes()), Some(Builtin::Russian | Builtin::Cyrillic(_)))
}

pub(super) fn charmap() -> Charmap {
    unsafe { locale_charmap(uselocale(ptr::null_mut())) }
}

/// Return the encoding selected by the current LC_CTYPE.
pub fn ctype_codeset() -> LocaleCodeset {
    LocaleCodeset::for_charmap(charmap())
}

#[no_mangle]
pub extern "C" fn __dcpu_mb_cur_max() -> usize {
    if charmap() == Charmap::Utf8 { 4 } else { 1 }
}

/// # Safety
/// A non-null name and the process environment must contain readable C strings.
#[no_mangle]
pub unsafe extern "C" fn setlocale(category: c_int, name: *const c_char) -> *mut c_char {
    let Some(mask) = category_mask(category) else { return ptr::null_mut() };
    if LOCALE_LOCK.lock().is_err() {
        return ptr::null_mut();
    }
    let result: Result<*mut c_char, u32> = (|| {
        if !name.is_null() {
            let locale = unsafe { selected(mask, CStr::from_ptr(name), GLOBAL) }?;
            unsafe { GLOBAL = locale };
            GLOBAL_MONETARY.store(ptr::from_ref(locale.monetary()).cast_mut(), Ordering::Release);
            GLOBAL_COLLATION.store(ptr::from_ref(locale.collation()).cast_mut(), Ordering::Release);
            GLOBAL_NUMERIC.store(ptr::from_ref(locale.numeric()).cast_mut(), Ordering::Release);
            GLOBAL_TIME.store(ptr::from_ref(locale.time()).cast_mut(), Ordering::Release);
            GLOBAL_CTYPE.store(ptr::from_ref(locale.ctype()).cast_mut(), Ordering::Release);
        }
        Ok(unsafe { (&*ptr::addr_of!(GLOBAL)).name(category as usize).as_ptr().cast_mut() })
    })();
    let _ = LOCALE_LOCK.unlock();
    match result {
        Ok(name) => name,
        Err(error) => {
            super::failure(error as c_int);
            ptr::null_mut()
        }
    }
}

#[no_mangle]
pub extern "C" fn localeconv() -> *mut Lconv {
    let active = unsafe { uselocale(ptr::null_mut()) };
    // POSIX permits invalidation by setlocale and changing the active locale.
    let locale = if active == LC_GLOBAL_LOCALE { ptr::addr_of_mut!(GLOBAL) } else { active };
    unsafe { ptr::addr_of_mut!((*locale).conventions) }
}

fn allocate_locale(value: Locale) -> *mut Locale {
    let locale = super::malloc(core::mem::size_of::<Locale>()).cast::<Locale>();
    if !locale.is_null() {
        unsafe { locale.write(value) };
    }
    locale
}

/// # Safety
/// A non-null name and the process environment must contain readable C strings.
/// A non-null base must be an uninstalled locale returned by libc.
#[no_mangle]
pub unsafe extern "C" fn newlocale(mask: c_int, name: *const c_char, base: *mut Locale) -> *mut Locale {
    if mask & !LC_ALL_MASK != 0 || name.is_null() || base == LC_GLOBAL_LOCALE {
        super::failure(EINVAL as c_int);
        return ptr::null_mut();
    }
    let previous = if base.is_null() { Locale::POSIX } else { unsafe { *base } };
    let locale = match unsafe { selected(mask, CStr::from_ptr(name), previous) } {
        Ok(locale) => locale,
        Err(error) => {
            super::failure(error as c_int);
            return ptr::null_mut();
        }
    };
    if base.is_null() {
        allocate_locale(locale)
    } else {
        unsafe { base.write(locale) };
        base
    }
}

/// # Safety
/// The handle must name a live locale or the global locale.
#[no_mangle]
pub unsafe extern "C" fn duplocale(locale: *mut Locale) -> *mut Locale {
    if locale.is_null() {
        super::failure(EINVAL as c_int);
        return ptr::null_mut();
    }
    let Some(locale) = (unsafe { snapshot(locale) }) else { return ptr::null_mut(); };
    allocate_locale(locale)
}

/// # Safety
/// The handle must name a live locale that is currently uninstalled.
#[no_mangle]
pub unsafe extern "C" fn freelocale(locale: *mut Locale) {
    if locale != LC_GLOBAL_LOCALE {
        unsafe { super::free(locale.cast()) };
    }
}

/// # Safety
/// A non-null handle must name a live locale or the global locale.
#[no_mangle]
pub unsafe extern "C" fn uselocale(locale: *mut Locale) -> *mut Locale {
    // The fourth word in the thread control block is the selected locale.
    #[cfg(all(target_arch = "aarch64", target_os = "none"))]
    let current = &raw mut super::CURRENT;
    #[cfg(target_arch = "dcpu32")]
    let current = unsafe { super::__dcpu_errno_location().add(3).cast::<*mut Locale>() };
    let previous = unsafe { current.read() };
    if !locale.is_null() {
        let selected = if locale == LC_GLOBAL_LOCALE { ptr::null_mut() } else { locale };
        unsafe { current.write(selected) };
    }
    if previous.is_null() { LC_GLOBAL_LOCALE } else { previous }
}

/// # Safety
/// The handle must name a live locale or the global locale.
#[no_mangle]
pub unsafe extern "C" fn getlocalename_l(category: c_int, locale: *mut Locale) -> *const c_char {
    if category_mask(category).is_none() || locale.is_null() {
        super::failure(EINVAL as c_int);
        return ptr::null();
    }
    let category = category as usize;
    if locale != LC_GLOBAL_LOCALE {
        return unsafe { (*locale).name(category).as_ptr() };
    }

    #[cfg(all(target_arch = "aarch64", target_os = "none"))]
    use super::{locale_name_buffer, LOCALE_NAME_BYTES};
    #[cfg(target_arch = "dcpu32")]
    use crate::pthread::keys::{locale_name_buffer, LOCALE_NAME_BYTES};
    const _: () = assert!(COMPOSITE_CAPACITY <= LOCALE_NAME_BYTES);

    let result: Result<*const c_char, u32> = (|| {
        let buffer = locale_name_buffer()?;
        LOCALE_LOCK.lock()?;
        let bytes = unsafe { (&*ptr::addr_of!(GLOBAL)).name(category) }.to_bytes_with_nul();
        unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), buffer, bytes.len()) };
        LOCALE_LOCK.unlock()?;
        Ok(buffer.cast::<c_char>().cast_const())
    })();
    result.unwrap_or_else(|error| {
        super::failure(error as c_int);
        ptr::null()
    })
}
