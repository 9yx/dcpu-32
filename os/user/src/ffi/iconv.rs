//! POSIX conversion descriptor lifetime and C buffer cursors.

use core::{
    ffi::{c_char, c_int, c_void, CStr},
    mem::{size_of, MaybeUninit},
    ptr, slice,
};

use crate::{encoding::conversion::{Converter, Stream}, pthread::Mutex, E2BIG, EBADF, EINVAL};

use super::{failure, free, malloc};

struct Descriptor {
    stream: Stream,
    next: *mut Descriptor,
}

static LOCK: Mutex = Mutex::new();
static mut OPEN: *mut Descriptor = ptr::null_mut();
const INVALID: *mut c_void = ptr::without_provenance_mut(usize::MAX);

pub(crate) fn reset_lock_in_child() {
    LOCK.reset_in_child();
}

fn with_descriptors<T>(operation: impl FnOnce() -> Result<T, u32>) -> Result<T, u32> {
    LOCK.lock()?;
    let result = operation();
    let _ = LOCK.unlock();
    result
}

/// # Safety
/// Both names must point to readable NUL-terminated strings.
#[no_mangle]
pub unsafe extern "C" fn iconv_open(tocode: *const c_char, fromcode: *const c_char) -> *mut c_void {
    let target = unsafe { CStr::from_ptr(tocode) }.to_bytes();
    let source = unsafe { CStr::from_ptr(fromcode) }.to_bytes();
    let Some(converter) = Converter::new(target, source) else {
        failure(EINVAL as c_int);
        return INVALID;
    };
    let storage = malloc(size_of::<Descriptor>()).cast::<Descriptor>();
    if storage.is_null() {
        return INVALID;
    }
    if let Err(errno) = with_descriptors(|| {
        unsafe {
            storage.write(Descriptor {
                stream: converter.stream(),
                next: OPEN,
            });
            OPEN = storage;
        }
        Ok(())
    }) {
        unsafe { free(storage.cast()) };
        failure(errno as c_int);
        return INVALID;
    }
    storage.cast()
}

fn find_link(cd: *mut c_void) -> *mut *mut Descriptor {
    let mut link = ptr::addr_of_mut!(OPEN);
    unsafe {
        loop {
            let current = link.read();
            if current.is_null() || current.cast::<c_void>() == cd {
                return link;
            }
            link = ptr::addr_of_mut!((*current).next);
        }
    }
}

#[no_mangle]
pub extern "C" fn iconv_close(cd: *mut c_void) -> c_int {
    match with_descriptors(|| {
        let link = find_link(cd);
        let descriptor = unsafe { link.read() };
        if descriptor.is_null() {
            return Err(EBADF);
        }
        unsafe { link.write((*descriptor).next) };
        Ok(descriptor)
    }) {
        Ok(descriptor) => {
            unsafe { free(descriptor.cast()) };
            0
        }
        Err(errno) => failure(errno as c_int) as c_int,
    }
}

/// # Safety
/// A non-null input cursor must be readable. During conversion, the four
/// cursor and count slots must be writable and distinct. The buffers must
/// be disjoint and valid for their respective lengths.
#[no_mangle]
pub unsafe extern "C" fn iconv(
    cd: *mut c_void,
    inbuf: *mut *mut c_char,
    inbytesleft: *mut usize,
    outbuf: *mut *mut c_char,
    outbytesleft: *mut usize,
) -> usize {
    with_descriptors(|| unsafe { convert(cd, inbuf, inbytesleft, outbuf, outbytesleft) })
        .unwrap_or_else(|errno| failure(errno as c_int) as usize)
}

// The registry lock keeps the descriptor live and protects its stream state.
unsafe fn convert(
    cd: *mut c_void,
    inbuf: *mut *mut c_char,
    inbytesleft: *mut usize,
    outbuf: *mut *mut c_char,
    outbytesleft: *mut usize,
) -> Result<usize, u32> {
    let descriptor = unsafe { find_link(cd).read() };
    if descriptor.is_null() {
        return Err(EBADF);
    }
    let input = if inbuf.is_null() { ptr::null_mut() } else { unsafe { inbuf.read() } };
    let stream = unsafe { &mut (*descriptor).stream };
    if input.is_null() {
        stream.reset();
        return Ok(0);
    }
    let input_len = unsafe { inbytesleft.read() };
    if input_len == 0 {
        return Ok(0);
    }
    if outbuf.is_null() {
        return Err(E2BIG);
    }
    let output = unsafe { outbuf.read() };
    let output_len = unsafe { outbytesleft.read() };
    let destination = if output_len == 0 {
        &mut []
    } else {
        if output.is_null() {
            return Err(E2BIG);
        }
        unsafe { slice::from_raw_parts_mut(output.cast::<MaybeUninit<u8>>(), output_len) }
    };
    let source = unsafe { slice::from_raw_parts(input.cast(), input_len) };
    let progress = stream.convert(source, destination);
    let written = progress.output.len();
    unsafe {
        inbuf.write(input.add(progress.consumed));
        inbytesleft.write(input_len - progress.consumed);
        if written != 0 {
            outbuf.write(output.add(written));
            outbytesleft.write(output_len - written);
        }
    }
    match progress.error {
        None => Ok(progress.nonidentical),
        Some(errno) => Err(errno),
    }
}
