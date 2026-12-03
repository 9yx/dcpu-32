//! POSIX C locale and locale object adapter.

use core::ffi::{c_char, c_int, CStr};
use core::ptr;

use crate::{pthread::Mutex, EINVAL, ENOENT};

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
pub struct Locale {
    messages: MessageName,
}

pub const LC_GLOBAL_LOCALE: *mut Locale = ptr::without_provenance_mut(usize::MAX);

const POSIX_NAME: &CStr = c"C";
const EMPTY: *mut c_char = c"".as_ptr().cast_mut();
pub(super) const NUMERIC_RADIX: &CStr = c".";
const LOCALE_ENV: [&CStr; LC_ALL as usize] = [c"LC_CTYPE", c"LC_NUMERIC", c"LC_TIME",
    c"LC_COLLATE", c"LC_MONETARY", c"LC_MESSAGES"];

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

static mut CONVENTIONS: Lconv = Lconv {
    decimal_point: NUMERIC_RADIX.as_ptr().cast_mut(),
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

fn category_mask(category: c_int) -> Option<c_int> {
    match category {
        LC_ALL => Some(LC_ALL_MASK),
        LC_CTYPE..=LC_MESSAGES => Some(1 << category),
        _ => None,
    }
}

const MESSAGE_LIMIT: usize = 64;
const COMPOSITE: &[u8] = b"LC_CTYPE=C;LC_NUMERIC=C;LC_TIME=C;LC_COLLATE=C;LC_MONETARY=C;LC_MESSAGES=";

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
        if name.is_empty() || name.len() >= MESSAGE_LIMIT || matches!(name, b"." | b"..")
            || !name.iter().all(|byte| byte.is_ascii_alphanumeric() || b"_.@-".contains(byte))
        {
            return None;
        }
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
static mut MESSAGES: MessageName = MessageName::C;
static mut COMPOSITE_NAME: [u8; COMPOSITE.len() + MESSAGE_LIMIT] = [0; COMPOSITE.len() + MESSAGE_LIMIT];

pub(crate) fn reset_lock_in_child() {
    LOCALE_LOCK.reset_in_child();
}

unsafe fn environment_value<'a>(name: &CStr) -> Option<&'a [u8]> {
    let value = unsafe { super::getenv(name.as_ptr()) };
    if value.is_null() || unsafe { *value } == 0 {
        return None;
    }
    Some(unsafe { CStr::from_ptr(value) }.to_bytes())
}

unsafe fn selected(mask: c_int, name: &CStr, mut messages: MessageName) -> Option<MessageName> {
    let name = name.to_bytes();
    if mask == LC_ALL_MASK {
        if let Some(message) = name.strip_prefix(COMPOSITE) {
            return MessageName::new(message);
        }
    }
    let all = name.is_empty().then(|| unsafe { environment_value(c"LC_ALL") }).flatten();
    let lang = if name.is_empty() {
        unsafe { environment_value(c"LANG") }.unwrap_or(b"C")
    } else {
        name
    };
    for (index, variable) in LOCALE_ENV.iter().enumerate() {
        if mask & (1 << index) == 0 {
            continue;
        }
        let value = if name.is_empty() {
            all.or_else(|| unsafe { environment_value(variable) }).unwrap_or(lang)
        } else {
            lang
        };
        if index == LC_MESSAGES as usize {
            messages = MessageName::new(value)?;
        } else if !matches!(value, b"C" | b"POSIX") {
            return None;
        }
    }
    Some(messages)
}

pub(super) unsafe fn message_locale(locale: *mut Locale) -> Option<MessageName> {
    if !locale.is_null() && locale != LC_GLOBAL_LOCALE {
        return Some(unsafe { (*locale).messages });
    }
    LOCALE_LOCK.lock().ok()?;
    let result = unsafe { MESSAGES };
    let _ = LOCALE_LOCK.unlock();
    Some(result)
}

/// # Safety
/// A non-null name and the process environment must contain readable C strings.
#[no_mangle]
pub unsafe extern "C" fn setlocale(category: c_int, name: *const c_char) -> *mut c_char {
    let Some(mask) = category_mask(category) else { return ptr::null_mut() };
    if LOCALE_LOCK.lock().is_err() {
        return ptr::null_mut();
    }
    let result = (|| {
        if !name.is_null() {
            let messages = unsafe { selected(mask, CStr::from_ptr(name), MESSAGES) }?;
            let mut composite = [0; COMPOSITE.len() + MESSAGE_LIMIT];
            composite[..COMPOSITE.len()].copy_from_slice(COMPOSITE);
            composite[COMPOSITE.len()..COMPOSITE.len() + messages.bytes().len()].copy_from_slice(messages.bytes());
            unsafe {
                MESSAGES = messages;
                COMPOSITE_NAME = composite;
            }
        }
        let pointer = match category {
            LC_MESSAGES => (&raw mut MESSAGES).cast::<c_char>(),
            LC_ALL if unsafe { MESSAGES }.bytes() != b"C" => (&raw mut COMPOSITE_NAME).cast::<c_char>(),
            _ => POSIX_NAME.as_ptr().cast_mut(),
        };
        Some(pointer)
    })();
    let _ = LOCALE_LOCK.unlock();
    result.unwrap_or(ptr::null_mut())
}

#[no_mangle]
pub extern "C" fn localeconv() -> *mut Lconv {
    ptr::addr_of_mut!(CONVENTIONS)
}

fn allocate_locale(messages: MessageName) -> *mut Locale {
    let locale = super::malloc(core::mem::size_of::<Locale>()).cast::<Locale>();
    if !locale.is_null() {
        unsafe { locale.write(Locale { messages }) };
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
    let previous = if base.is_null() { MessageName::C } else { unsafe { (*base).messages } };
    let Some(messages) = (unsafe { selected(mask, CStr::from_ptr(name), previous) }) else {
        super::failure(ENOENT as c_int);
        return ptr::null_mut();
    };
    if base.is_null() {
        allocate_locale(messages)
    } else {
        unsafe { (*base).messages = messages; }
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
    let Some(messages) = (unsafe { message_locale(locale) }) else { return ptr::null_mut(); };
    allocate_locale(messages)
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
        return ptr::null();
    }
    if category == LC_MESSAGES {
        if locale == LC_GLOBAL_LOCALE {
            return unsafe { setlocale(LC_MESSAGES, ptr::null()) };
        }
        return unsafe { (&raw const (*locale).messages).cast() };
    }
    POSIX_NAME.as_ptr()
}
