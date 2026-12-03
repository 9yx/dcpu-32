//! Load catalogs through the guest filesystem and keep each snapshot immutable.

use core::{
    ffi::{c_char, c_int, c_void, CStr},
    mem::size_of,
    ptr, slice,
};

use crate::{
    allocator::{allocate, release, ALIGN},
    message_catalog::{self, Layout},
    protocol::PATH_MAX,
    pthread::Mutex,
    stat::{S_IFMT, S_IFREG},
    EBADF, EINVAL, EIO, ENAMETOOLONG, ENOENT, ENOMEM, O_CLOEXEC, O_NONBLOCK, O_RDONLY,
};

const NL_CAT_LOCALE: c_int = 1;
const ENOMSG: u32 = 42;
const FAILED: *mut c_void = ptr::without_provenance_mut(usize::MAX);

struct Catalog {
    next: *mut Catalog,
    length: usize,
    layout: Layout,
}

struct Storage(*mut Catalog);

impl Drop for Storage {
    fn drop(&mut self) {
        unsafe { release(self.0.cast()) };
    }
}

static LOCK: Mutex = Mutex::new();
static mut OPEN: *mut Catalog = ptr::null_mut();

pub(crate) fn reset_lock_in_child() {
    LOCK.reset_in_child();
}

fn with_catalogs<T>(operation: impl FnOnce(*mut *mut Catalog) -> Result<T, u32>) -> Result<T, u32> {
    LOCK.lock()?;
    let result = operation(&raw mut OPEN);
    let _ = LOCK.unlock();
    result
}

fn load(path: &[u8]) -> Result<Storage, u32> {
    let fd = crate::client::open_internal(path, O_RDONLY | O_CLOEXEC | O_NONBLOCK)?;
    let result = (|| {
        let stat = crate::fstat(fd)?;
        if stat.st_mode & S_IFMT != S_IFREG {
            return Err(ENOENT);
        }
        let length = usize::try_from(stat.st_size).map_err(|_| ENOMEM)?;
        let size = size_of::<Catalog>()
            .checked_add(length)
            .filter(|&size| size <= isize::MAX as usize)
            .ok_or(ENOMEM)?;
        let address = allocate(size, ALIGN).cast::<Catalog>();
        if address.is_null() {
            return Err(ENOMEM);
        }
        let storage = Storage(address);
        let output = unsafe { address.add(1).cast::<u8>() };
        // Initialized memory also lets a failed or short read drop the snapshot.
        let bytes = unsafe {
            output.write_bytes(0, length);
            slice::from_raw_parts_mut(output, length)
        };
        let mut done = 0;
        while done < bytes.len() {
            let count = crate::client::read_uncancellable(fd, &mut bytes[done..])?;
            if count == 0 {
                return Err(ENOENT);
            }
            if count > bytes.len() - done {
                return Err(EIO);
            }
            done += count;
        }
        let layout = Layout::parse(bytes).ok_or(ENOENT)?;
        unsafe {
            address.write(Catalog {
                next: ptr::null_mut(),
                length,
                layout,
            })
        };
        Ok(storage)
    })();
    let closed = crate::close(fd);
    result.and_then(|catalog| closed.map(|()| catalog))
}

unsafe fn environment(name: &CStr) -> Option<&'static [u8]> {
    let pointer = unsafe { super::getenv(name.as_ptr()) };
    (!pointer.is_null()).then(|| unsafe { CStr::from_ptr(pointer) }.to_bytes())
}

unsafe fn locate(name: &[u8], flag: c_int) -> Result<Storage, u32> {
    if name.is_empty() {
        return Err(ENOENT);
    }
    if name.contains(&b'/') {
        return load(name);
    }

    let use_env = crate::client::startup_ids_match().unwrap_or(false);
    let lookup = |variable| use_env.then(|| unsafe { environment(variable) }).flatten();
    let locale = if flag == NL_CAT_LOCALE {
        let name = unsafe { super::setlocale(super::LC_MESSAGES, ptr::null()) };
        unsafe { CStr::from_ptr(name) }.to_bytes()
    } else {
        lookup(c"LANG")
            .filter(|value| !value.is_empty())
            .unwrap_or(b"C")
    };
    let mut path = [0; PATH_MAX - 1];
    let mut error = ENOENT;
    // Keep searching after missing, inaccessible or malformed candidates.
    let templates = lookup(c"NLSPATH").map(|value| value.split(|&byte| byte == b':'));
    for template in templates.into_iter().flatten().chain([
        b"/usr/share/locale/%L/LC_MESSAGES/%N".as_slice(),
        b"/usr/share/locale/C/LC_MESSAGES/%N".as_slice(),
    ]) {
        let Some(expanded) = message_catalog::expand(template, name, locale, &mut path) else {
            if error == ENOENT {
                error = ENAMETOOLONG;
            }
            continue;
        };
        match load(expanded) {
            Ok(catalog) => return Ok(catalog),
            Err(ENOENT) => (),
            Err(next) => error = next,
        }
    }
    Err(error)
}

fn descriptor(link: *mut *mut Catalog, target: *mut c_void) -> Option<*mut *mut Catalog> {
    let mut link = link;
    loop {
        let catalog = unsafe { link.read() };
        if catalog.is_null() {
            return None;
        }
        if catalog.cast() == target {
            return Some(link);
        }
        link = unsafe { &raw mut (*catalog).next };
    }
}

/// # Safety
/// A non-null name must point to a readable NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn catopen(name: *const c_char, flag: c_int) -> *mut c_void {
    if name.is_null() || !matches!(flag, 0 | NL_CAT_LOCALE) {
        super::failure(EINVAL as c_int);
        return FAILED;
    }
    let result = unsafe { locate(CStr::from_ptr(name).to_bytes(), flag) }.and_then(|catalog| {
        with_catalogs(|head| {
            let address = catalog.0;
            unsafe {
                (*address).next = head.read();
                head.write(address);
            }
            core::mem::forget(catalog);
            Ok(address.cast())
        })
    });
    result.unwrap_or_else(|error| {
        super::failure(error as c_int);
        FAILED
    })
}

/// The returned message is valid until the caller closes the catalog.
#[no_mangle]
pub extern "C" fn catgets(
    handle: *mut c_void,
    set: c_int,
    message: c_int,
    fallback: *const c_char,
) -> *mut c_char {
    with_catalogs(|head| {
        let link = descriptor(head, handle).ok_or(EBADF)?;
        let address = unsafe { link.read() };
        let catalog = unsafe { &*address };
        let bytes = unsafe { slice::from_raw_parts(address.add(1).cast::<u8>(), catalog.length) };
        let position = catalog.layout.find(bytes, set, message).ok_or(ENOMSG)?;
        Ok(unsafe { bytes.as_ptr().add(position) }
            .cast::<c_char>()
            .cast_mut())
    })
    .unwrap_or_else(|error| {
        super::failure(error as c_int);
        fallback.cast_mut()
    })
}

#[no_mangle]
pub extern "C" fn catclose(handle: *mut c_void) -> c_int {
    match with_catalogs(|head| {
        let link = descriptor(head, handle).ok_or(EBADF)?;
        let address = unsafe { link.read() };
        unsafe { link.write((*address).next) };
        Ok(Storage(address))
    }) {
        Ok(_) => 0,
        Err(error) => super::failure(error as c_int) as c_int,
    }
}
