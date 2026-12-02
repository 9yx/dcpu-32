//! POSIX conversion descriptor lifetime and C buffer cursors.

use core::{
    ffi::{c_char, c_int, c_void, CStr},
    mem::{size_of, MaybeUninit},
    ptr, slice,
};

use crate::{encoding::conversion::Converter, E2BIG, EBADF, EINVAL};

use super::{failure, free, malloc};

struct Descriptor {
    converter: Converter,
    next: *mut Descriptor,
}

// Each guest address space has one thread. The API is not async-signal-safe.
static mut OPEN: *mut Descriptor = ptr::null_mut();
const INVALID: *mut c_void = ptr::without_provenance_mut(usize::MAX);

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
    unsafe {
        storage.write(Descriptor {
            converter,
            next: OPEN,
        });
        OPEN = storage;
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
    let link = find_link(cd);
    let descriptor = unsafe { link.read() };
    if descriptor.is_null() {
        return failure(EBADF as c_int) as c_int;
    }
    unsafe {
        link.write((*descriptor).next);
        free(descriptor.cast());
    }
    0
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
    let descriptor = unsafe { find_link(cd).read() };
    if descriptor.is_null() {
        return failure(EBADF as c_int) as usize;
    }
    if inbuf.is_null() {
        return 0;
    }
    let input = unsafe { inbuf.read() };
    if input.is_null() {
        // All supported codesets are stateless and emit no reset bytes.
        return 0;
    }
    let input_len = unsafe { inbytesleft.read() };
    if input_len == 0 {
        return 0;
    }
    if outbuf.is_null() {
        return failure(E2BIG as c_int) as usize;
    }
    let output = unsafe { outbuf.read() };
    let output_len = unsafe { outbytesleft.read() };
    let destination = if output_len == 0 {
        &mut []
    } else {
        if output.is_null() {
            return failure(E2BIG as c_int) as usize;
        }
        unsafe { slice::from_raw_parts_mut(output.cast::<MaybeUninit<u8>>(), output_len) }
    };
    let source = unsafe { slice::from_raw_parts(input.cast(), input_len) };
    let progress = unsafe { (*descriptor).converter }.convert(source, destination);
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
        None => progress.nonidentical,
        Some(errno) => failure(errno as c_int) as usize,
    }
}
