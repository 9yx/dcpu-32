//! Guest network database ABI and shared record storage.
use core::{ffi::{c_char, c_int}, mem::{size_of, MaybeUninit}, ptr, slice};
use crate::{accounts::Cursor, client::open_internal as open, close, pread, protocols, ENOMEM, ENOENT, EOVERFLOW, ERANGE, O_CLOEXEC, O_CLOFORK, O_RDONLY};

pub(super) const EAI_BADFLAGS: c_int = -1;
pub(super) const EAI_NONAME: c_int = -2;
pub(super) const EAI_AGAIN: c_int = -3;
pub(super) const EAI_FAIL: c_int = -4;
pub(super) const EAI_FAMILY: c_int = -6;
pub(super) const EAI_SOCKTYPE: c_int = -7;
pub(super) const EAI_SERVICE: c_int = -8;
pub(super) const EAI_MEMORY: c_int = -10;
pub(super) const EAI_SYSTEM: c_int = -11;
pub(super) const EAI_OVERFLOW: c_int = -12;

pub(super) fn resolve_error(error: u32) -> i32 {
    match error {
        ENOMEM => EAI_MEMORY,
        EOVERFLOW => EAI_OVERFLOW,
        _ => { super::failure(error as i32); EAI_SYSTEM }
    }
}

/// Return immutable C-locale text, including for codes outside the resolver ABI.
#[no_mangle]
pub extern "C" fn gai_strerror(code: c_int) -> *const c_char {
    match code {
        EAI_BADFLAGS => c"Invalid address lookup flags",
        EAI_NONAME => c"Name or service is unknown",
        EAI_AGAIN => c"Temporary failure in name resolution",
        EAI_FAIL => c"Unrecoverable name resolution failure",
        EAI_FAMILY => c"Unsupported address family or invalid address length",
        EAI_SOCKTYPE => c"Unsupported socket type",
        EAI_SERVICE => c"Service unavailable for socket type",
        EAI_MEMORY => c"Memory allocation failure",
        EAI_SYSTEM => c"System error",
        EAI_OVERFLOW => c"Result exceeds buffer capacity",
        _ => c"Unknown address lookup error",
    }.as_ptr()
}

pub(super) struct Database<T> {
    cursor: Cursor,
    stay_open: bool,
    record: MaybeUninit<T>,
    buffer: *mut u8,
}

impl<T> Database<T> {
    pub const fn new(path: &'static [u8]) -> Self {
        Self { cursor: Cursor::new(path), stay_open: false, record: MaybeUninit::uninit(), buffer: ptr::null_mut() }
    }

    pub fn reset(&mut self, stay_open: c_int) {
        self.stay_open = stay_open != 0;
        super::status_result(self.cursor.rewind());
    }

    pub fn end(&mut self) {
        self.stay_open = false;
        super::status_result(self.cursor.end());
    }

    pub unsafe fn read(&mut self, lookup: bool,
        mut parse: impl FnMut(*mut c_char, usize, usize) -> Result<Option<T>, u32>,
    ) -> *mut T {
        if lookup {
            if let Err(e) = self.cursor.rewind() {
                super::failure(e as c_int);
                return ptr::null_mut();
            }
        }
        let result = unsafe { super::account::next_owned(&mut self.cursor, &mut self.record, &mut self.buffer,
            |fd, pos, storage, size| scan(fd, pos, storage, size, &mut parse)) };
        if lookup && !self.stay_open { let _ = self.cursor.end(); }
        result
    }
}

// Store the aligned, NULL-terminated alias vector after the line. Terminate each field
// in place once all pointers have been computed.
pub(super) unsafe fn pack(address: *mut u8, used: usize, capacity: usize, end: usize,
    aliases_start: usize,
) -> Result<*mut *mut c_char, u32> {
    let base = address as usize;
    let alias_text = unsafe { slice::from_raw_parts(address.add(aliases_start), end - aliases_start) };
    let width = size_of::<*mut c_char>();
    let vector = (used + 1).next_multiple_of(width);
    let count = protocols::words(alias_text).count();
    if vector > capacity || count + 1 > (capacity - vector) / width { return Err(ERANGE); }
    unsafe {
        let aliases = address.add(vector).cast::<*mut c_char>();
        for (index, alias) in protocols::words(alias_text).enumerate() {
            aliases.add(index).write(address.add(alias.as_ptr() as usize - base).cast());
        }
        aliases.add(count).write(ptr::null_mut());
        for b in slice::from_raw_parts_mut(address, end) {
            if b.is_ascii_whitespace() { *b = 0; }
        }
        address.add(end).write(0);
        Ok(aliases)
    }
}

/// A lookup owns its descriptor and scratch space independently of enumeration.
pub(super) fn lookup(path: &[u8], mut visit: impl FnMut(&[u8]) -> Result<bool, u32>) -> Result<bool, u32> {
    let fd = match open(path, O_RDONLY | O_CLOEXEC | O_CLOFORK) {
        Err(ENOENT) => return Ok(false),
        result => result?,
    };
    let mut local = [0u8; 512];
    let mut heap = ptr::null_mut();
    let mut buffer = local.as_mut_ptr();
    let mut size = local.len();
    let mut resume = 0i64;
    let result = loop {
        let result = unsafe { scan(fd, resume, buffer.cast(), size, &mut |line, used, _| {
            let bytes = slice::from_raw_parts(line.cast(), used);
            let text = bytes.split(|&b| b == b'#').next().unwrap();
            let found = visit(text)?;
            // On buffer growth restart at the incomplete line, preserving prior results.
            resume = resume.checked_add(used as i64 + 1).ok_or(EOVERFLOW)?;
            Ok(found.then_some(()))
        }) };
        match result {
            Err(ERANGE) => match unsafe { super::allocation::grow_buffer(heap, size + 1) } {
                Ok((grown, capacity)) => { heap = grown; buffer = grown; size = capacity; }
                Err(error) => break Err(error),
            },
            result => break result.map(|record| record.is_some()),
        }
    };
    unsafe { crate::allocator::release(heap) };
    let closed = close(fd);
    result.and_then(|found| closed.map(|()| found))
}

unsafe fn scan<T>(fd: i32, start: i64, storage: *mut c_char, size: usize, parse: &mut impl FnMut(*mut c_char, usize, usize) -> Result<Option<T>, u32>)
    -> Result<Option<(T, i64)>, u32>
{
    let mut pos = start;
    let mut used = 0;
    let mut block = [0; 512];
    loop {
        let count = pread(fd, &mut block, pos)?;
        for &b in &block[..count] {
            pos = pos.checked_add(1).ok_or(EOVERFLOW)?;
            if b != b'\n' {
                if used + 1 >= size { return Err(ERANGE); }
                unsafe { storage.add(used).write(b as c_char) };
                used += 1;
            } else {
                if let Some(record) = parse(storage, used, size)? {
                    return Ok(Some((record, pos - start)));
                }
                used = 0;
            }
        }
        if count == 0 {
            return Ok(parse(storage, used, size)?.map(|record| (record, pos - start)));
        }
    }
}

pub(super) enum Query<'a, T> { Next, Name(&'a [u8]), Number(T) }

// The text and the aligned, NULL-terminated alias vector share the owned buffer.
pub(super) unsafe fn numbered<T: PartialEq>(storage: *mut c_char, used: usize, capacity: usize, query: &Query<'_, T>,
    decode: impl FnOnce(&[u8]) -> Option<protocols::Entry<'_, T>>,
) -> Result<Option<(*mut c_char, *mut *mut c_char, T)>, u32> {
    let address = storage.cast::<u8>();
    let line = unsafe { slice::from_raw_parts(address, used) };
    let end = line.iter().position(|&b| b == b'#').unwrap_or(line.len());
    let Some(entry) = decode(&line[..end]) else { return Ok(None) };
    let base = address as usize;
    let offset = entry.name.as_ptr() as usize - base;
    let number = entry.number;
    match query {
        Query::Number(n) if *n != number => return Ok(None),
        Query::Name(q) if *q != entry.name && !protocols::words(entry.aliases).any(|a| a == *q) => return Ok(None),
        _ => {}
    }
    let alias_start = entry.aliases.as_ptr() as usize - base;
    let aliases = unsafe { pack(address, used, capacity, end, alias_start) }?;
    Ok(Some((unsafe { address.add(offset).cast() }, aliases, number)))
}
