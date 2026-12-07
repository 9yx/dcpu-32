//! File adapter for compiled locale categories.

use core::{ffi::{c_char, CStr}, mem::{size_of, MaybeUninit}, ptr, slice};

use crate::{
    calendar::TimeLocale,
    dirent::{DT_DIR, DT_LNK, DT_UNKNOWN, DirEntry},
    encoding::conversion::LocaleCodeset,
    encoding::conversion::Converter,
    format::NumericLocale,
    locale_data::{
        CTYPE_CATEGORY, DIRECTORY, MESSAGE_CATEGORY, MONETARY_CATEGORY, NUMERIC_CATEGORY, RECORD_MAX, STOP_GROUPING,
        TIME_CATEGORY, Messages, Monetary, Numeric, TimeFields, TimeRecord, read_time_record, read_width_record, recorded_text_codeset,
        classes::{ctype_payload, read_builtin_ctype_record, read_class_record},
        collation::{BuiltinOrder, COLLATE_CATEGORY, UnicodeOrder, read_builtin_record as read_builtin_collation, read_record as read_collation},
    },
    pthread::Mutex,
    stat::{S_IFMT, S_IFREG},
    EACCES, EFBIG, EINTR, EINVAL, ELOOP, ENAMETOOLONG, ENOENT, ENOMEM, ENOTDIR, EPERM,
    O_CLOEXEC, O_DIRECTORY, O_NONBLOCK, O_RDONLY, PATH_MAX, close, fstat, open, read, read_dir,
};


struct Record {
    next: *mut Record,
    length: usize,
    numeric: *const NumericLocale,
    monetary: *const MonetaryProfile,
    time: *const TimeLocale,
    ctype: *const super::CtypeProfile,
    collation: *const super::CollationProfile,
}

pub(super) struct MonetaryProfile {
    pub data: Monetary<'static>,
    pub grouping: &'static CStr,
    pub currency_string: &'static CStr,
}

fn profile_storage<T>(grouping: &'static CStr, extra: usize) -> Result<(*mut T, &'static CStr), u32> {
    let groups = grouping.to_bytes_with_nul();
    let node = super::super::malloc(size_of::<T>() + groups.len() + extra).cast::<T>();
    if node.is_null() {
        return Err(ENOMEM);
    }
    unsafe {
        let bytes = node.add(1).cast::<u8>();
        ptr::copy_nonoverlapping(groups.as_ptr(), bytes, groups.len());
        if groups.len() >= 2 && groups[groups.len() - 2] == STOP_GROUPING {
            bytes.add(groups.len() - 2).write(c_char::MAX as u8);
        }
        let grouping = CStr::from_bytes_with_nul_unchecked(slice::from_raw_parts(bytes, groups.len()));
        Ok((node, grouping))
    }
}

static LOCK: Mutex = Mutex::new();
static mut RECORDS: *mut Record = ptr::null_mut();
static mut PRIMARY_EQUIVALENCES: Option<crate::locale_data::collation::CollationRecord<'static>> = None;

pub(super) fn reset_lock_in_child() {
    LOCK.reset_in_child();
}

pub(super) fn primary_equivalences(codeset: LocaleCodeset) -> Option<crate::locale_data::collation::CollationRecord<'static>> {
    LOCK.lock().ok()?;
    // The locale cache owns the read-only snapshot for the life of the process.
    let record = unsafe {
        let cached = PRIMARY_EQUIVALENCES.or_else(load_primary_equivalences);
        PRIMARY_EQUIVALENCES = cached;
        cached
    };
    LOCK.unlock().ok()?;
    record.map(|record| record.for_pattern_codeset(codeset))
}

fn load_primary_equivalences() -> Option<crate::locale_data::collation::CollationRecord<'static>> {
    use crate::{allocator::{allocate, release, ALIGN}, locale_data::collation::CollationRecord};

    const CAPACITY: usize = 65537;
    let fd = open(b"/usr/share/i18n/primary-equivalences.bin", O_RDONLY | O_NONBLOCK | O_CLOEXEC).ok()?;
    let buffer = allocate(CAPACITY, ALIGN);
    if buffer.is_null() {
        let _ = close(fd);
        return None;
    }
    let buffer_bytes = unsafe {
        buffer.write_bytes(0, CAPACITY);
        slice::from_raw_parts_mut(buffer, CAPACITY)
    };
    let bytes = read_record(fd, buffer_bytes);
    let _ = close(fd);
    let record = bytes.ok().and_then(|length| CollationRecord::with_equivalents(LocaleCodeset::UTF8, &buffer_bytes[..length]));
    if record.is_none() {
        unsafe { release(buffer) };
    }
    record
}

fn parse_ctype(bytes: &'static [u8]) -> Option<super::CtypeProfile> {
    let (bytes, charmap_source) = ctype_payload(bytes)?;
    if let Some(codeset) = read_builtin_ctype_record(bytes) {
        Some(super::CtypeProfile { charmap: codeset.charmap(), charmap_source, widths: None, classes: None })
    } else if let Some(classes) = read_class_record(bytes) {
        Some(super::CtypeProfile { charmap: classes.codeset.charmap(), charmap_source, widths: classes.widths, classes: Some(classes) })
    } else {
        let widths = read_width_record(bytes)?;
        Some(super::CtypeProfile { charmap: widths.codeset.charmap(), charmap_source, widths: Some(widths), classes: None })
    }
}

pub(super) fn ctype(name: &[u8]) -> Result<&'static super::CtypeProfile, u32> {
    ctype_at(name, None)
}

pub(super) fn ctype_at(name: &[u8], search: Option<&[u8]>) -> Result<&'static super::CtypeProfile, u32> {
    lookup_at(name, CTYPE_CATEGORY, search, |bytes| ctype_codeset(bytes).is_some(), |record| {
        unsafe {
            if (*record).ctype.is_null() {
                let data = parse_ctype(payload(record)).ok_or(EINVAL)?;
                let profile = super::super::malloc(size_of::<super::CtypeProfile>()).cast::<super::CtypeProfile>();
                if profile.is_null() {
                    return Err(ENOMEM);
                }
                profile.write(data);
                (*record).ctype = profile;
            }
            Ok(&*(*record).ctype)
        }
    })?.ok_or(ENOENT)
}

pub(super) fn collation_at(
    name: &[u8], search: Option<&[u8]>,
) -> Result<&'static super::CollationProfile, u32> {
    lookup_at(name, COLLATE_CATEGORY, search, |bytes| collation_codeset(bytes).is_some(), |record| {
        unsafe {
            let bytes = payload(record);
            let builtin = read_builtin_collation(bytes);
            match builtin {
                Some(BuiltinOrder::Byte) => return Ok(&super::BYTE_COLLATION),
                Some(BuiltinOrder::Unicode(order, codeset)) if codeset.name() == b"UTF-8" => {
                    return Ok(match order {
                        UnicodeOrder::Russian => &super::RUSSIAN_COLLATION,
                        UnicodeOrder::Root => &super::ROOT_COLLATION,
                    });
                }
                _ => {}
            }
            if (*record).collation.is_null() {
                let data = match builtin {
                    Some(BuiltinOrder::Unicode(order, codeset)) => super::CollationProfile::Unicode(order, codeset),
                    _ => super::CollationProfile::Installed(read_collation(bytes).ok_or(EINVAL)?),
                };
                let profile = super::super::malloc(size_of::<super::CollationProfile>()).cast::<super::CollationProfile>();
                if profile.is_null() {
                    return Err(ENOMEM);
                }
                profile.write(data);
                (*record).collation = profile;
            }
            Ok(&*(*record).collation)
        }
    })?.ok_or(ENOENT)
}

pub(super) fn messages(name: &[u8]) -> Result<Messages<'static>, u32> {
    if name == b"C" {
        return Ok(Messages::POSIX);
    }

    lookup(name, MESSAGE_CATEGORY, |bytes| Messages::from_record(bytes).is_some(), |record| {
        Messages::from_record(unsafe { payload(record) }).ok_or(EINVAL)
    }).map(|data| data.unwrap_or_else(|| super::builtin_messages(name)))
}

pub(super) fn numeric(name: &[u8]) -> Result<&'static NumericLocale, u32> {
    lookup(name, NUMERIC_CATEGORY, |bytes| Numeric::from_record(bytes).is_some(), |record| {
        // The record cache lock serializes publication of the profile.
        unsafe {
            if (*record).numeric.is_null() {
                let bytes = payload(record);
                let number = Numeric::from_record(bytes).ok_or(EINVAL)?;
                let radix_character = number.radix_character(recorded_text_codeset(NUMERIC_CATEGORY, bytes)).ok_or(EINVAL)?;
                let (node, grouping) = profile_storage::<NumericLocale>(number.grouping, 0)?;
                node.write(NumericLocale {
                    radix: number.radix, radix_character, thousands: number.thousands, grouping, separator: number.separator,
                });
                (*record).numeric = node;
            }
            Ok(&*(*record).numeric)
        }
    })?.ok_or(ENOENT)
}

pub(super) fn monetary(name: &[u8]) -> Result<&'static MonetaryProfile, u32> {
    lookup(name, MONETARY_CATEGORY, |bytes| Monetary::from_record(bytes).is_some(), cached_monetary)?.ok_or(ENOENT)
}

pub(super) fn builtin_monetary(name: &[u8]) -> Result<&'static MonetaryProfile, u32> {
    let mut buffer = [0; RECORD_MAX];
    let (bytes, _) = super::write_builtin_locale_category(name, MONETARY_CATEGORY, &mut buffer)?.ok_or(ENOENT)?;
    cache(bytes, &cached_monetary)
}

fn cached_monetary(record: *mut Record) -> Result<&'static MonetaryProfile, u32> {
    unsafe {
        if (*record).monetary.is_null() {
            let data = Monetary::from_record(payload(record)).ok_or(EINVAL)?;
            let symbol = data.currency.to_bytes();
            let prefix = match (data.settings[2], data.settings[5]) {
                (1, 1) => Some(b'-'),
                (0, 0) => Some(b'+'),
                _ => None,
            }.filter(|_| !symbol.is_empty());
            let extra = prefix.map_or(0, |_| symbol.len() + 2);
            let (node, grouping) = profile_storage::<MonetaryProfile>(data.grouping, extra)?;
            let currency_string = if let Some(prefix) = prefix {
                let bytes = node.add(1).cast::<u8>().add(grouping.to_bytes_with_nul().len());
                bytes.write(prefix);
                ptr::copy_nonoverlapping(symbol.as_ptr(), bytes.add(1), symbol.len());
                bytes.add(extra - 1).write(0);
                CStr::from_bytes_with_nul_unchecked(slice::from_raw_parts(bytes, extra))
            } else {
                c""
            };
            node.write(MonetaryProfile { data, grouping, currency_string });
            (*record).monetary = node;
        }
        Ok(&*(*record).monetary)
    }
}

pub(super) fn time(name: &[u8]) -> Result<&'static TimeLocale, u32> {
    lookup(name, TIME_CATEGORY, |bytes| read_time_record(bytes).is_some(), cached_time)?.ok_or(ENOENT)
}

pub(super) fn builtin_time(name: &[u8]) -> Result<&'static TimeLocale, u32> {
    let mut buffer = [0; RECORD_MAX];
    let (bytes, _) = super::write_builtin_locale_category(name, TIME_CATEGORY, &mut buffer)?.ok_or(ENOENT)?;
    cache(bytes, &cached_time)
}

fn cached_time(record: *mut Record) -> Result<&'static TimeLocale, u32> {
    // Both locale sources use the same immutable, interned calendar profile.
    unsafe {
        if (*record).time.is_null() {
            let time = read_time_record(payload(record)).ok_or(EINVAL)?;
            (*record).time = allocate_time(time)?;
        }
        Ok(&*(*record).time)
    }
}

fn allocate_time(record: TimeRecord<'static>) -> Result<&'static TimeLocale, u32> {
    let codeset = record.codeset.name();
    if codeset == b"UTF-8" {
        let node = super::super::malloc(size_of::<TimeLocale>()).cast::<TimeLocale>();
        if node.is_null() {
            return Err(ENOMEM);
        }
        unsafe {
            node.write(TimeLocale::from_fields(record.fields));
            return Ok(&*node);
        }
    }

    let converter = Converter::new(codeset, b"UTF-8").ok_or(EINVAL)?;
    // Single-byte output never exceeds the UTF-8 input, including NULs.
    let capacity = record.fields.iter().map(|field| field.to_bytes_with_nul().len()).sum();
    let nodes = super::super::malloc(size_of::<[TimeLocale; 2]>() + capacity).cast::<TimeLocale>();
    if nodes.is_null() {
        return Err(ENOMEM);
    }
    unsafe {
        let bytes = slice::from_raw_parts_mut(nodes.add(2).cast(), capacity);
        let Some(fields) = encode_time(record.fields, converter, bytes) else {
            super::super::free(nodes.cast());
            return Err(EINVAL);
        };
        nodes.write(TimeLocale::from_fields(record.fields));
        nodes.add(1).write(TimeLocale::from_encoded_fields(fields, record.codeset, &*nodes));
        Ok(&*nodes.add(1))
    }
}

fn encode_time<'a>(
    mut fields: TimeFields<'a>, converter: Converter, mut output: &'a mut [MaybeUninit<u8>],
) -> Option<TimeFields<'a>> {
    for field in &mut fields {
        let progress = converter.convert(field.to_bytes_with_nul(), output);
        if progress.error.is_some() || progress.nonidentical != 0 {
            return None;
        }
        let length = progress.output.len();
        let (bytes, tail) = output.split_at_mut(length);
        // The converter initialized these bytes.
        *field = CStr::from_bytes_with_nul(unsafe { slice::from_raw_parts(bytes.as_ptr().cast(), bytes.len()) }).ok()?;
        output = tail;
    }
    Some(fields)
}

const CATEGORIES: &[&[u8]] = &[CTYPE_CATEGORY, COLLATE_CATEGORY, TIME_CATEGORY, MESSAGE_CATEGORY, NUMERIC_CATEGORY, MONETARY_CATEGORY];

fn ctype_codeset(bytes: &[u8]) -> Option<LocaleCodeset> {
    let (bytes, _) = ctype_payload(bytes)?;
    read_builtin_ctype_record(bytes).or_else(|| read_class_record(bytes).map(|classes| classes.codeset))
        .or_else(|| read_width_record(bytes).map(|widths| widths.codeset))
}

fn collation_codeset(bytes: &[u8]) -> Option<LocaleCodeset> {
    read_builtin_collation(bytes).map(BuiltinOrder::codeset)
        .or_else(|| read_collation(bytes).map(|record| record.codeset()))
}

fn valid_record(category: &[u8], bytes: &[u8]) -> bool {
    match category {
        CTYPE_CATEGORY => ctype_codeset(bytes).is_some(),
        COLLATE_CATEGORY => collation_codeset(bytes).is_some(),
        TIME_CATEGORY => read_time_record(bytes).is_some(),
        MESSAGE_CATEGORY => Messages::from_record(bytes).is_some(),
        NUMERIC_CATEGORY => Numeric::from_record(bytes).is_some(),
        MONETARY_CATEGORY => Monetary::from_record(bytes).is_some(),
        _ => false,
    }
}

pub(super) fn visit_names(search: &[u8], mut visit: impl FnMut(&[u8])) -> Result<(), u32> {
    let roots = search_roots(Some(search));
    let mut record = [0; RECORD_MAX + 1];
    let mut check = |name: &[u8]| {
        for &category in CATEGORIES {
            let category_available = locate(roots.clone(), |root| {
                let bytes = read_category(root, name, category, &mut record)?;
                Ok(valid_record(category, bytes))
            });
            match category_available {
                Ok(Some((true, _))) => {
                    visit(name);
                    break;
                }
                Ok(_) | Err(EINVAL | EFBIG | EACCES | EPERM | ELOOP) => (),
                Err(error) => return Err(error),
            }
        }
        Ok(())
    };
    for root in roots.clone() {
        let fd = match open(root, O_RDONLY | O_DIRECTORY | O_CLOEXEC) {
            Ok(fd) => fd,
            Err(ENOENT | ENOTDIR | EACCES | EPERM | ELOOP) => continue,
            Err(error) => return Err(error),
        };
        let read = collect_names(fd, &mut check);
        let closed = close(fd);
        read.and(closed)?;
    }
    Ok(())
}

fn collect_names(fd: i32, visit: &mut impl FnMut(&[u8]) -> Result<(), u32>) -> Result<(), u32> {
    let mut entries = [DirEntry::EMPTY; 4];
    loop {
        let count = match read_dir(fd, &mut entries, 0) {
            Err(EINTR) => continue,
            result => result?,
        };
        if count == 0 {
            return Ok(());
        }
        for entry in &entries[..count] {
            if !matches!(entry.d_type, DT_DIR | DT_LNK | DT_UNKNOWN) {
                continue;
            }
            let name = entry.name();
            if crate::locale_data::valid_name(name) {
                visit(name)?;
            }
        }
    }
}

pub(super) fn record_for_copy(
    name: &[u8], category: &[u8], search: &[u8],
) -> Result<Option<super::InstalledLocaleRecord>, u32> {
    let valid = |bytes: &[u8]| valid_record(category, bytes);
    let Some((bytes, root)) = find(name, category, Some(search), valid, |record| {
        Ok(unsafe { payload(record) })
    })? else {
        return Ok(None);
    };
    if let Some(source) = recorded_text_codeset(category, bytes) {
        return Ok(Some(super::InstalledLocaleRecord { bytes, codeset: Some(source) }));
    }
    let ascii = |text: &CStr| text.to_bytes().is_ascii();
    let (encoding, portable) = match category {
        CTYPE_CATEGORY => (ctype_codeset(bytes), false),
        COLLATE_CATEGORY => (collation_codeset(bytes), false),
        TIME_CATEGORY => (read_time_record(bytes).map(|record| record.codeset), false),
        MESSAGE_CATEGORY => (None, Messages::from_record(bytes).is_some_and(|messages| {
            ascii(messages.yes) && ascii(messages.no)
        })),
        NUMERIC_CATEGORY => (None, Numeric::from_record(bytes).is_some_and(|numeric| {
            ascii(numeric.radix) && ascii(numeric.thousands)
                && numeric.separator.is_none_or(|scalar| scalar.is_ascii())
        })),
        MONETARY_CATEGORY => (None, Monetary::from_record(bytes).is_some_and(|money| {
            [money.international, money.currency, money.radix, money.thousands, money.positive, money.negative]
                .into_iter().all(ascii)
        })),
        _ => return Err(EINVAL),
    };
    if portable {
        return Ok(Some(super::InstalledLocaleRecord { bytes, codeset: None }));
    }
    let source_codeset = match encoding {
        Some(encoding) => encoding,
        None => load(root, name, CTYPE_CATEGORY, &|bytes| ctype_codeset(bytes).is_some(),
            &|record| ctype_codeset(unsafe { payload(record) }).ok_or(EINVAL))?,
    };
    Ok(Some(super::InstalledLocaleRecord { bytes, codeset: Some(source_codeset) }))
}

fn lookup<T>(
    name: &[u8], category: &[u8], valid: impl Fn(&[u8]) -> bool,
    access: impl Fn(*mut Record) -> Result<T, u32>,
) -> Result<Option<T>, u32> {
    lookup_at(name, category, None, valid, access)
}

fn lookup_at<T>(
    name: &[u8], category: &[u8], search: Option<&[u8]>, valid: impl Fn(&[u8]) -> bool,
    access: impl Fn(*mut Record) -> Result<T, u32>,
) -> Result<Option<T>, u32> {
    find(name, category, search, valid, access).map(|found| found.map(|(data, _)| data))
}

fn find<'a, T>(
    name: &[u8], category: &[u8], search: Option<&'a [u8]>, valid: impl Fn(&[u8]) -> bool,
    access: impl Fn(*mut Record) -> Result<T, u32>,
) -> Result<Option<(T, &'a [u8])>, u32> {
    locate(search_roots(search), |root| load(root, name, category, &valid, &access))
}

fn search_roots(search: Option<&[u8]>) -> impl Iterator<Item = &[u8]> + Clone {
    let search = search.unwrap_or_else(|| {
        let variable = unsafe { super::super::getenv(c"LOCPATH".as_ptr()) };
        if variable.is_null() { b"" } else { unsafe { CStr::from_ptr(variable) }.to_bytes() }
    });
    let search = if !search.is_empty() && crate::client::startup_ids_match() != Ok(true) { b"" } else { search };
    search.split(|&byte| byte == b':').filter(|root| !root.is_empty())
        .chain(core::iter::once(DIRECTORY))
}

fn locate<'a, T>(
    roots: impl Iterator<Item = &'a [u8]>, mut read: impl FnMut(&'a [u8]) -> Result<T, u32>,
) -> Result<Option<(T, &'a [u8])>, u32> {
    for root in roots {
        match read(root) {
            Ok(data) => return Ok(Some((data, root))),
            Err(ENOENT | ENOTDIR) => (),
            Err(error) => return Err(error),
        }
    }
    Ok(None)
}

fn load<T>(
    root: &[u8], name: &[u8], category: &[u8], valid: &impl Fn(&[u8]) -> bool,
    access: &impl Fn(*mut Record) -> Result<T, u32>,
) -> Result<T, u32> {
    let mut record = [0; RECORD_MAX + 1];
    let bytes = read_category(root, name, category, &mut record)?;
    if !valid(bytes) {
        return Err(EINVAL);
    }
    cache(bytes, access)
}

fn cache<T>(bytes: &[u8], access: &impl Fn(*mut Record) -> Result<T, u32>) -> Result<T, u32> {
    LOCK.lock()?;
    let stored = unsafe { intern(bytes) }.and_then(access);
    let unlocked = LOCK.unlock();
    let stored = stored?;
    unlocked?;
    Ok(stored)
}

fn read_category<'a>(
    root: &[u8], name: &[u8], category: &[u8], record: &'a mut [u8; RECORD_MAX + 1],
) -> Result<&'a [u8], u32> {
    let mut path = [0; PATH_MAX];
    let mut length = 0usize;
    for field in [root, b"/", name, b"/", category] {
        let end = length.checked_add(field.len()).ok_or(ENAMETOOLONG)?;
        path.get_mut(length..end).ok_or(ENAMETOOLONG)?.copy_from_slice(field);
        length = end;
    }
    let fd = open(&path[..length], O_RDONLY | O_NONBLOCK | O_CLOEXEC)?;
    let result = read_record(fd, record);
    let closed = close(fd);
    let length = result?;
    closed?;

    Ok(&record[..length])
}

fn read_record(fd: i32, output: &mut [u8]) -> Result<usize, u32> {
    if fstat(fd)?.st_mode & S_IFMT != S_IFREG {
        return Err(EINVAL);
    }
    let mut length = 0;
    while length < output.len() {
        match read(fd, &mut output[length..]) {
            Ok(0) => return Ok(length),
            Ok(count) => length += count,
            Err(EINTR) => (),
            Err(error) => return Err(error),
        }
    }
    Err(EFBIG)
}

// Keep immutable data for the lifetime of the process. Multiple locale
// objects, and C pointers returned by nl_langinfo, can share one record.
// Caller holds LOCK.
unsafe fn payload(record: *const Record) -> &'static [u8] {
    unsafe { slice::from_raw_parts(record.add(1).cast(), (*record).length) }
}

unsafe fn intern(bytes: &[u8]) -> Result<*mut Record, u32> {
    unsafe {
        let mut current = RECORDS;
        while !current.is_null() {
            if payload(current) == bytes {
                return Ok(current);
            }
            current = (*current).next;
        }

        let node = super::super::malloc(size_of::<Record>() + bytes.len()).cast::<Record>();
        if node.is_null() {
            return Err(ENOMEM);
        }
        node.write(Record {
            next: RECORDS, length: bytes.len(), numeric: ptr::null(), monetary: ptr::null(), time: ptr::null(),
            ctype: ptr::null(), collation: ptr::null(),
        });
        let payload = node.add(1).cast::<u8>();
        ptr::copy_nonoverlapping(bytes.as_ptr(), payload, bytes.len());
        RECORDS = node;
        Ok(node)
    }
}
