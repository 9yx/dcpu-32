//! POSIX gettext bindings and immutable catalog snapshots.
use core::{
    ffi::{c_char, c_int, c_ulong, CStr},
    mem::{size_of, MaybeUninit},
    ptr, slice,
};

use crate::{
    allocator::{allocate, release, ALIGN},
    encoding::conversion::Converter,
    message_catalog::{self, mo::Layout},

    stat::{S_IFMT, S_IFREG},
    EINTR, EINVAL, ENOMEM, ENOENT, O_CLOEXEC, O_NONBLOCK, O_RDONLY, PATH_MAX,
};

#[cfg(target_arch = "dcpu32")]
use crate::pthread::Mutex;
#[cfg(all(target_arch = "aarch64", target_os = "none"))]
use super::Mutex;
use super::locale::{self, Locale, MessageName, LC_MESSAGES};

const DEFAULT_DOMAIN: &CStr = c"messages";
const DEFAULT_DIRECTORY: &CStr = c"/usr/share/locale";
const CATEGORIES: [&[u8]; 6] = [
    b"LC_CTYPE", b"LC_NUMERIC", b"LC_TIME", b"LC_COLLATE", b"LC_MONETARY", b"LC_MESSAGES",
];

struct State {
    domain: *mut c_char,
    bindings: *mut Binding,
    catalogs: *mut Catalog,
    converted: *mut Converted,
}

struct Binding {
    next: *mut Binding,
    name: *mut c_char,
    directory: *mut c_char,
    codeset: *mut c_char,
}

struct Catalog {
    next: *mut Catalog,
    name_length: usize,
    length: usize,
    layout: Layout,
}

struct Converted {
    next: *mut Converted,
    source: *const u8,
    codeset: *mut c_char,
}

struct Allocation(*mut u8);

impl Allocation {
    fn new(size: usize) -> Result<Self, u32> {
        if size > isize::MAX as usize {
            return Err(ENOMEM);
        }
        let pointer = allocate(size, ALIGN);
        if pointer.is_null() { Err(ENOMEM) } else { Ok(Self(pointer)) }
    }

    fn keep(self) {
        core::mem::forget(self);
    }
}

impl Drop for Allocation {
    fn drop(&mut self) {
        unsafe { release(self.0) };
    }
}

static LOCK: Mutex = Mutex::new();
static mut STATE: State = State {
    domain: ptr::null_mut(),
    bindings: ptr::null_mut(),
    catalogs: ptr::null_mut(),
    converted: ptr::null_mut(),
};

pub(crate) fn reset_lock_in_child() {
    LOCK.reset_in_child();
}

fn with_state<T>(operation: impl FnOnce(&mut State) -> Result<T, u32>) -> Result<T, u32> {
    LOCK.lock()?;
    // The state lock protects every list and settings pointer.
    let result = operation(unsafe { &mut *(&raw mut STATE) });
    let _ = LOCK.unlock();
    result
}

fn copy_string(bytes: &[u8]) -> Result<*mut c_char, u32> {
    let owned = Allocation::new(bytes.len().checked_add(1).ok_or(ENOMEM)?)?;
    let pointer = owned.0;
    unsafe {
        ptr::copy_nonoverlapping(bytes.as_ptr(), pointer, bytes.len());
        pointer.add(bytes.len()).write(0);
    }
    owned.keep();
    Ok(pointer.cast())
}

fn valid_domain(bytes: &[u8]) -> bool {
    !bytes.is_empty() && bytes.len() < PATH_MAX && !matches!(bytes, b"." | b"..")
        && !bytes.contains(&b'/')
}

fn read_catalog(fd: i32, path: &[u8]) -> Result<Allocation, u32> {
    let stat = crate::fstat(fd)?;
    if stat.st_mode & S_IFMT != S_IFREG {
        return Err(ENOENT);
    }
    let length = usize::try_from(stat.st_size).map_err(|_| ENOMEM)?;
    let total = size_of::<Catalog>().checked_add(path.len())
        .and_then(|bytes| bytes.checked_add(length)).ok_or(ENOMEM)?;
    let allocation = Allocation::new(total)?;
    let catalog = allocation.0.cast::<Catalog>();
    let name = unsafe { catalog.add(1).cast::<u8>() };
    let bytes = unsafe {
        ptr::copy_nonoverlapping(path.as_ptr(), name, path.len());
        let data = name.add(path.len());
        data.write_bytes(0, length);
        slice::from_raw_parts_mut(data, length)
    };
    let mut remaining = &mut bytes[..];
    while !remaining.is_empty() {
        let count = match crate::client::read_uncancellable(fd, remaining) {
            Ok(0) => return Err(ENOENT),
            Ok(count) => count,
            Err(EINTR) => continue,
            Err(error) => return Err(error),
        };
        remaining = remaining.get_mut(count..).ok_or(ENOENT)?;
    }
    let layout = Layout::parse(bytes).ok_or(ENOENT)?;
    unsafe {
        catalog.write(Catalog { next: ptr::null_mut(), name_length: path.len(), length, layout });
    }
    Ok(allocation)
}

impl State {
    fn domain(&self) -> *mut c_char {
        if self.domain.is_null() { DEFAULT_DOMAIN.as_ptr().cast_mut() } else { self.domain }
    }

    fn binding(&self, domain: &[u8]) -> *mut Binding {
        let mut current = self.bindings;
        while !current.is_null() {
            unsafe {
                if CStr::from_ptr((*current).name).to_bytes() == domain {
                    break;
                }
                current = (*current).next;
            }
        }
        current
    }

    fn catalog(&mut self, path: &[u8]) -> Result<*const Catalog, u32> {
        let mut current = self.catalogs;
        while !current.is_null() {
            unsafe {
                let name = slice::from_raw_parts(current.add(1).cast::<u8>(), (*current).name_length);
                if name == path {
                    return Ok(current);
                }
                current = (*current).next;
            }
        }
        let fd = crate::client::open_internal(path, O_RDONLY | O_CLOEXEC | O_NONBLOCK)?;
        let result = read_catalog(fd, path);
        let closed = crate::close(fd);
        let allocation = result.and_then(|catalog| closed.map(|()| catalog))?;
        let catalog = allocation.0.cast::<Catalog>();
        unsafe { (*catalog).next = self.catalogs };
        self.catalogs = catalog;
        allocation.keep();
        Ok(catalog)
    }

    fn convert(&mut self, text: &[u8], source: &[u8], target: &[u8]) -> Option<*mut c_char> {
        let mut previous = self.converted;
        while !previous.is_null() {
            unsafe {
                if (*previous).source == text.as_ptr() && CStr::from_ptr((*previous).codeset).to_bytes() == target {
                    return Some(previous.add(1).cast());
                }
                previous = (*previous).next;
            }
        }
        let converter = Converter::new(target, source)?;
        let capacity = text.len().checked_mul(4)?.checked_add(1)?;
        let owned = Allocation::new(size_of::<Converted>().checked_add(capacity)?).ok()?;
        let record = owned.0.cast::<Converted>();
        let output = unsafe { slice::from_raw_parts_mut(record.add(1).cast::<MaybeUninit<u8>>(), capacity) };
        let progress = converter.convert(text, output);
        if progress.error.is_some() || progress.nonidentical != 0 || progress.consumed != text.len() {
            return None;
        }
        let length = progress.output.len();
        let codeset = copy_string(target).ok()?;
        unsafe { record.write(Converted { next: self.converted, source: text.as_ptr(), codeset }) };
        output[length].write(0);
        self.converted = record;
        owned.keep();
        Some(record.wrapping_add(1).cast())
    }

    fn translation(
        &mut self, catalog: *const Catalog, key: &[u8], n: Option<u32>, target: &[u8],
    ) -> Result<*mut c_char, u32> {
        let layout = unsafe { (*catalog).layout };
        let data = unsafe {
            slice::from_raw_parts(catalog.add(1).cast::<u8>().add((*catalog).name_length), (*catalog).length)
        };
        let text = layout.translated(data, key, n).filter(|text| !text.is_empty()).ok_or(ENOENT)?;
        match layout.charset(data) {
            Some(source) if !source.eq_ignore_ascii_case(target) => {
                self.convert(text, source, target).ok_or(ENOENT)
            }
            _ => Ok(text.as_ptr().cast::<c_char>().cast_mut()),
        }
    }
}

fn environment(name: &CStr) -> Option<&'static [u8]> {
    let address = unsafe { super::getenv(name.as_ptr()) };
    if address.is_null() {
        return None;
    }
    let value = unsafe { CStr::from_ptr(address) }.to_bytes();
    (!value.is_empty()).then_some(value)
}

fn path_from_parts<'a>(output: &'a mut [u8], parts: &[&[u8]]) -> Option<&'a [u8]> {
    let mut used = 0usize;
    for part in parts {
        let end = used.checked_add(part.len())?;
        output.get_mut(used..end)?.copy_from_slice(part);
        used = end;
    }
    Some(&output[..used])
}

fn locate(
    state: &mut State, domain: &[u8], directory: &[u8], category: &[u8], name: &[u8],
) -> Result<*const Catalog, u32> {
    let mut path = [0; PATH_MAX - 1];
    let use_env = crate::client::startup_ids_match().unwrap_or(false);
    if use_env {
        if let Some(templates) = environment(c"NLSPATH") {
            for template in templates.split(|&byte| byte == b':') {
                if let Some(expanded) = message_catalog::expand(template, domain, name, &mut path) {
                    if let Ok(catalog) = state.catalog(expanded) {
                        return Ok(catalog);
                    }
                }
            }
        }
    }

    let languages = use_env.then(|| environment(c"LANGUAGE")).flatten();
    for locale in languages.into_iter().flat_map(|list| list.split(|&byte| byte == b':'))
        .chain(core::iter::once(name))
    {
        if locale == b"C" || locale == b"POSIX" {
            return Err(ENOENT);
        }
        if MessageName::new(locale).is_none() {
            continue;
        }
        let path = path_from_parts(
            &mut path, &[directory, b"/", locale, b"/", category, b"/", domain, message_catalog::mo::FILE_SUFFIX],
        );
        if let Some(path) = path {
            if let Ok(catalog) = state.catalog(path) {
                return Ok(catalog);
            }
        }
    }
    Err(ENOENT)
}

unsafe fn lookup(
    domain: *const c_char, msgid: *const c_char, plural: *const c_char, n: Option<u32>,
    category: c_int, object: *mut Locale,
) -> *mut c_char {
    let fallback = if n.is_some_and(|n| n != 1) { plural } else { msgid }.cast_mut();
    let errno = super::__dcpu_errno_location();
    let old_errno = unsafe { errno.read() };
    let result = (|| {
        let category_name = *CATEGORIES.get(category as usize)?;
        // Non-message categories currently only have C locale data.
        if category != LC_MESSAGES || msgid.is_null() {
            return None;
        }
        let locale = unsafe { locale::message_locale(object) }?;
        if matches!(locale.bytes(), b"C" | b"C.UTF-8") {
            return None;
        }
        with_state(|state| {
            let domain = if domain.is_null() || unsafe { *domain } == 0 { state.domain() } else { domain.cast_mut() };
            let domain = unsafe { CStr::from_ptr(domain) }.to_bytes();
            if !valid_domain(domain) {
                return Err(EINVAL);
            }
            let binding = state.binding(domain);
            let directory = if binding.is_null() || unsafe { (*binding).directory.is_null() } {
                DEFAULT_DIRECTORY.to_bytes()
            } else {
                unsafe { CStr::from_ptr((*binding).directory) }.to_bytes()
            };
            let target = if binding.is_null() || unsafe { (*binding).codeset.is_null() } {
                unsafe { super::locale::locale_charmap(object) }.name().to_bytes()
            } else {
                unsafe { CStr::from_ptr((*binding).codeset) }.to_bytes()
            };
            let catalog = locate(state, domain, directory, category_name, locale.bytes())?;
            let key = unsafe { CStr::from_ptr(msgid) }.to_bytes();
            state.translation(catalog, key, n, target)
        }).ok()
    })();
    unsafe { errno.write(old_errno) };
    result.unwrap_or(fallback)
}

/// The object must name a live locale or the global locale.
pub(super) unsafe fn libc_message(message: &'static CStr, object: *mut Locale) -> &'static CStr {
    let errno = super::__dcpu_errno_location();
    let saved = unsafe { errno.read() };
    let result = (|| {
        let (locale, charmap) = unsafe { locale::message_settings(object) }?;
        if matches!(locale.bytes(), b"C" | b"C.UTF-8") {
            return None;
        }
        let mut path = [0; PATH_MAX - 1];
        let path = path_from_parts(
            &mut path, &[DEFAULT_DIRECTORY.to_bytes(), b"/", locale.bytes(), b"/LC_MESSAGES/libc.mo"],
        )?;
        with_state(|state| {
            let catalog = state.catalog(path)?;
            state.translation(catalog, message.to_bytes(), None, charmap.name().to_bytes())
        }).ok()
    })();
    unsafe { errno.write(saved) };
    // Both catalog strings and converted strings live in immutable snapshots.
    result.map_or(message, |text| unsafe { CStr::from_ptr(text) })
}

#[no_mangle]
pub unsafe extern "C" fn textdomain(name: *const c_char) -> *mut c_char {
    with_state(|state| {
        if !name.is_null() {
            let bytes = unsafe { CStr::from_ptr(name) }.to_bytes();
            let new = if bytes.is_empty() {
                ptr::null_mut()
            } else {
                if !valid_domain(bytes) { return Err(EINVAL); }
                copy_string(bytes)?
            };
            let previous = core::mem::replace(&mut state.domain, new);
            unsafe { release(previous.cast()) };
        }
        Ok(state.domain())
    }).unwrap_or_else(failure)
}

unsafe fn bind(name: *const c_char, value: *const c_char, for_codeset: bool) -> *mut c_char {
    if name.is_null() || unsafe { *name } == 0 {
        return ptr::null_mut();
    }
    let name = unsafe { CStr::from_ptr(name) }.to_bytes();
    if !valid_domain(name) {
        return failure(EINVAL);
    }
    with_state(|state| {
        let mut binding = state.binding(name);
        if !value.is_null() {
            let bytes = unsafe { CStr::from_ptr(value) }.to_bytes();
            if bytes.is_empty() {
                return Err(EINVAL);
            }
            let allocated = if binding.is_null() {
                Some(Allocation::new(size_of::<Binding>())?)
            } else {
                None
            };
            let new_value = copy_string(bytes)?;
            if let Some(allocated) = allocated {
                let new_name = match copy_string(name) {
                    Ok(name) => name,
                    Err(error) => {
                        unsafe { release(new_value.cast()) };
                        return Err(error);
                    }
                };
                binding = allocated.0.cast();
                unsafe {
                    binding.write(Binding {
                        next: state.bindings, name: new_name, directory: ptr::null_mut(), codeset: ptr::null_mut(),
                    });
                }
                state.bindings = binding;
                allocated.keep();
            }
            let slot = unsafe {
                if for_codeset { &mut (*binding).codeset } else { &mut (*binding).directory }
            };
            let previous = core::mem::replace(slot, new_value);
            unsafe { release(previous.cast()) };
        }
        let pointer = if binding.is_null() {
            ptr::null_mut()
        } else if for_codeset {
            unsafe { (*binding).codeset }
        } else {
            unsafe { (*binding).directory }
        };
        if pointer.is_null() && !for_codeset {
            Ok(DEFAULT_DIRECTORY.as_ptr().cast_mut())
        } else {
            Ok(pointer)
        }
    }).unwrap_or_else(failure)
}

fn failure(error: u32) -> *mut c_char {
    super::failure(error as c_int);
    ptr::null_mut()
}

#[no_mangle]
pub unsafe extern "C" fn bindtextdomain(name: *const c_char, directory: *const c_char) -> *mut c_char {
    unsafe { bind(name, directory, false) }
}

#[no_mangle]
pub unsafe extern "C" fn bind_textdomain_codeset(name: *const c_char, codeset: *const c_char) -> *mut c_char {
    unsafe { bind(name, codeset, true) }
}

fn current_locale() -> *mut Locale {
    unsafe { locale::uselocale(ptr::null_mut()) }
}

#[no_mangle]
pub unsafe extern "C" fn gettext(msgid: *const c_char) -> *mut c_char {
    unsafe { gettext_l(msgid, current_locale()) }
}

#[no_mangle]
pub unsafe extern "C" fn gettext_l(msgid: *const c_char, locale: *mut Locale) -> *mut c_char {
    unsafe { dcgettext_l(ptr::null(), msgid, LC_MESSAGES, locale) }
}

#[no_mangle]
pub unsafe extern "C" fn dgettext(domain: *const c_char, msgid: *const c_char) -> *mut c_char {
    unsafe { dgettext_l(domain, msgid, current_locale()) }
}

#[no_mangle]
pub unsafe extern "C" fn dgettext_l(domain: *const c_char, msgid: *const c_char, locale: *mut Locale) -> *mut c_char {
    unsafe { dcgettext_l(domain, msgid, LC_MESSAGES, locale) }
}

#[no_mangle]
pub unsafe extern "C" fn dcgettext(domain: *const c_char, msgid: *const c_char, category: c_int) -> *mut c_char {
    unsafe { dcgettext_l(domain, msgid, category, current_locale()) }
}

#[no_mangle]
pub unsafe extern "C" fn dcgettext_l(
    domain: *const c_char, msgid: *const c_char, category: c_int, locale: *mut Locale,
) -> *mut c_char {
    unsafe { lookup(domain, msgid, ptr::null(), None, category, locale) }
}

#[no_mangle]
pub unsafe extern "C" fn ngettext(msgid: *const c_char, plural: *const c_char, n: c_ulong) -> *mut c_char {
    unsafe { ngettext_l(msgid, plural, n, current_locale()) }
}

#[no_mangle]
pub unsafe extern "C" fn ngettext_l(
    msgid: *const c_char, plural: *const c_char, n: c_ulong, locale: *mut Locale,
) -> *mut c_char {
    unsafe { dcngettext_l(ptr::null(), msgid, plural, n, LC_MESSAGES, locale) }
}

#[no_mangle]
pub unsafe extern "C" fn dngettext(
    domain: *const c_char, msgid: *const c_char, plural: *const c_char, n: c_ulong,
) -> *mut c_char {
    unsafe { dngettext_l(domain, msgid, plural, n, current_locale()) }
}

#[no_mangle]
pub unsafe extern "C" fn dngettext_l(
    domain: *const c_char, msgid: *const c_char, plural: *const c_char, n: c_ulong, locale: *mut Locale,
) -> *mut c_char {
    unsafe { dcngettext_l(domain, msgid, plural, n, LC_MESSAGES, locale) }
}

#[no_mangle]
pub unsafe extern "C" fn dcngettext(
    domain: *const c_char, msgid: *const c_char, plural: *const c_char, n: c_ulong, category: c_int,
) -> *mut c_char {
    unsafe { dcngettext_l(domain, msgid, plural, n, category, current_locale()) }
}

#[no_mangle]
pub unsafe extern "C" fn dcngettext_l(
    domain: *const c_char, msgid: *const c_char, plural: *const c_char, n: c_ulong, category: c_int, locale: *mut Locale,
) -> *mut c_char {
    unsafe { lookup(domain, msgid, plural, Some(n as u32), category, locale) }
}
