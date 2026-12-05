//! C wordexp ownership and the child process used to expand a list of words.

use core::{ffi::{CStr, c_char, c_int, c_void}, mem::{size_of, MaybeUninit}, ptr, slice};

use super::{command, pthread_cleanup};

use crate::{
    allocator::Buffer,
    spawn::{spawn_with, FileActions},
    wordexp::{self as protocol, BADVAL, NOSPACE, SYNTAX},
    EINTR, O_CLOEXEC, O_WRONLY,
};

const APPEND: c_int = 1;
const DOOFFS: c_int = 2;
const NOCMD: c_int = 4;
const REUSE: c_int = 8;
const SHOWERR: c_int = 16;
const UNDEF: c_int = 32;

#[repr(C)]
pub struct WordResult {
    we_wordc: usize,
    we_wordv: *mut *mut c_char,
    we_offs: usize,
}

struct Descriptor(i32);

impl Drop for Descriptor {
    fn drop(&mut self) {
        let _ = crate::close(self.0);
    }
}

struct Capture {
    bytes: Buffer<u8>,
    truncated: bool,
}

struct Expansion {
    reader: Option<Descriptor>,
    capture: Capture,
    child: i32,
}

unsafe extern "C" fn cancel_expansion(argument: *mut c_void) {
    // Cancellation exits the thread without unwinding this Rust stack.
    let Expansion { reader, capture, child } = unsafe { argument.cast::<Expansion>().read() };
    drop(reader);
    drop(capture);
    command::terminate_owned_shell(child);
}

unsafe fn expand(
    words: *const c_char, flags: c_int, environment: Option<&[&[u8]]>,
) -> Result<Capture, c_int> {
    let (reader, writer) = crate::pipe2(O_CLOEXEC).map_err(|_| NOSPACE)?;
    let (reader, writer) = (Descriptor(reader), Descriptor(writer));
    let mut actions = FileActions::new();
    actions.add_close(reader.0).map_err(|_| NOSPACE)?;
    actions.add_dup2(writer.0, 1).map_err(|_| NOSPACE)?;
    if writer.0 != 1 {
        actions.add_close(writer.0).map_err(|_| NOSPACE)?;
    }
    if flags & SHOWERR == 0 {
        actions.add_open(2, b"/dev/null", O_WRONLY, 0).map_err(|_| NOSPACE)?;
    }
    let bits = u8::from(flags & NOCMD != 0) * protocol::NO_COMMAND
        | u8::from(flags & UNDEF != 0) * protocol::REQUIRE_DEFINED;
    let mode = [b'0' + bits, 0];
    let child = spawn_with(Some(&actions), None, || {
        if let Some(environment) = environment {
            let argv = [b"sh".as_slice(), protocol::HELPER_OPTION, &mode[..1], unsafe { CStr::from_ptr(words) }.to_bytes()];
            let _ = crate::execve(b"/bin/sh", &argv, environment);
            return;
        }
        let argv = [
            c"sh".as_ptr(), c"--wordexp".as_ptr(), mode.as_ptr().cast(), words, ptr::null(),
        ];
        unsafe { super::exec::execv(c"/bin/sh".as_ptr(), argv.as_ptr()) };
    }).map_err(|_| NOSPACE)?;
    drop(writer);

    let fd = reader.0;
    let mut expansion = Expansion {
        reader: Some(reader), capture: Capture { bytes: Buffer::new(), truncated: false }, child,
    };
    let mut cleanup = MaybeUninit::uninit();
    unsafe { pthread_cleanup::__dcpu_cleanup_push(cleanup.as_mut_ptr(), cancel_expansion, ptr::addr_of_mut!(expansion).cast()) };
    let mut block = [0; 512];
    let read_ok = loop {
        match crate::read(fd, &mut block) {
            Ok(0) => break true,
            Ok(count) => {
                let capture = &mut expansion.capture;
                if !capture.truncated {
                    capture.truncated = count > protocol::MAX_PAYLOAD - capture.bytes.len()
                        || capture.bytes.extend(&block[..count]).is_err();
                }
            }
            Err(EINTR) => continue,
            Err(_) => break false,
        }
    };
    drop(expansion.reader.take());
    let status = command::wait(child);
    unsafe { pthread_cleanup::__dcpu_cleanup_pop(0) };
    let status = status.map_err(|_| SYNTAX)?;
    if !read_ok {
        return Err(NOSPACE);
    }
    if status & 0x7f != 0 {
        return Err(SYNTAX);
    }
    match (status >> 8) & 0xff {
        0 => Ok(expansion.capture),
        code @ (protocol::BADCHAR | BADVAL | protocol::CMDSUB | NOSPACE) => Err(code),
        _ => Err(SYNTAX),
    }
}

/// Expand a shell argument that must resolve to one nonempty word.
pub fn expand_single_word(words: &CStr, environment: &[&[u8]], output: &mut [u8]) -> Result<usize, c_int> {
    let capture = unsafe { expand(words.as_ptr(), 0, Some(environment)) }?;
    if capture.truncated {
        return Err(NOSPACE);
    }
    let word = capture.bytes.strip_suffix(&[0]).ok_or(BADVAL)?;
    if word.is_empty() || word.contains(&0) {
        return Err(BADVAL);
    }
    output.get_mut(..word.len()).ok_or(NOSPACE)?.copy_from_slice(word);
    Ok(word.len())
}

// The vector owns a one-word prefix storing the offset count. we_offs
// may remain uninitialized when WRDE_DOOFFS was omitted.
unsafe fn offsets(vector: *mut *mut c_char) -> usize {
    if vector.is_null() { 0 } else { unsafe { vector.cast::<usize>().sub(1).read() } }
}

unsafe fn install(result: *mut WordResult, flags: c_int, data: &[u8]) -> Result<(), c_int> {
    let appending = flags & APPEND != 0;
    let count_ptr = unsafe { ptr::addr_of_mut!((*result).we_wordc) };
    let vector_ptr = unsafe { ptr::addr_of_mut!((*result).we_wordv) };
    let (old_count, old) = if appending {
        unsafe { (count_ptr.read(), vector_ptr.read()) }
    } else {
        unsafe {
            count_ptr.write(0);
            vector_ptr.write(ptr::null_mut());
        }
        (0, ptr::null_mut())
    };
    let offset = if flags & DOOFFS != 0 {
        unsafe { ptr::addr_of!((*result).we_offs).read() }
    } else {
        0
    };
    if appending && !old.is_null() && unsafe { offsets(old) } != offset {
        return Err(SYNTAX);
    }
    let added = data.iter().filter(|&&byte| byte == 0).count();
    let first = offset.checked_add(old_count).ok_or(NOSPACE)?;
    let bytes = first.checked_add(added).and_then(|length| length.checked_add(2))
        .and_then(|length| length.checked_mul(size_of::<usize>()))
        .filter(|&length| length <= isize::MAX as usize).ok_or(NOSPACE)?;
    let base = if old.is_null() { ptr::null_mut() } else { unsafe { old.sub(1).cast() } };
    let block = unsafe { super::realloc(base, bytes) }.cast::<usize>();
    if block.is_null() {
        return Err(NOSPACE);
    }
    let vector = unsafe { block.add(1).cast::<*mut c_char>() };
    unsafe {
        block.write(offset);
        if old.is_null() {
            vector.write_bytes(0, offset);
        }
        vector.add(first).write(ptr::null_mut());
        vector_ptr.write(vector);
    }

    let mut next = first;
    for word in data.split_inclusive(|&byte| byte == 0).take(added) {
        let text = super::malloc(word.len()).cast::<u8>();
        if text.is_null() {
            return Err(NOSPACE);
        }
        unsafe {
            text.copy_from_nonoverlapping(word.as_ptr(), word.len());
            vector.add(next).write(text.cast());
            next += 1;
            vector.add(next).write(ptr::null_mut());
            count_ptr.write(next - offset);
        }
    }
    Ok(())
}

/// # Safety
/// result names a live expansion, or an expansion that returned WRDE_NOSPACE.
#[no_mangle]
pub unsafe extern "C" fn wordfree(result: *mut WordResult) {
    if result.is_null() {
        return;
    }
    let count = unsafe { ptr::addr_of_mut!((*result).we_wordc) };
    let slot = unsafe { ptr::addr_of_mut!((*result).we_wordv) };
    let vector = unsafe { slot.read() };
    if !vector.is_null() {
        let offset = unsafe { offsets(vector) };
        let words = unsafe { slice::from_raw_parts(vector.add(offset), count.read()) };
        for &word in words {
            unsafe { super::free(word.cast()) };
        }
        unsafe { super::free(vector.sub(1).cast()) };
    }
    unsafe {
        count.write(0);
        slot.write(ptr::null_mut());
    }
}

/// # Safety
/// words is a readable C string and result is writable. APPEND and REUSE
/// require a live prior expansion. DOOFFS requires an initialized offset.
#[no_mangle]
pub unsafe extern "C" fn wordexp(words: *const c_char, result: *mut WordResult, flags: c_int) -> c_int {
    if words.is_null() || result.is_null() || flags & !(APPEND | DOOFFS | NOCMD | REUSE | SHOWERR | UNDEF) != 0
        || flags & (APPEND | REUSE) == (APPEND | REUSE)
    {
        return SYNTAX;
    }
    let capture = unsafe { expand(words, flags, None) };
    if flags & REUSE != 0 {
        unsafe { wordfree(result) };
    }
    match capture {
        Ok(capture) => {
            if !capture.truncated && capture.bytes.last().is_some_and(|&last| last != 0) {
                return SYNTAX;
            }
            let installed = unsafe { install(result, flags, &capture.bytes) };
            installed.err().unwrap_or(if capture.truncated { NOSPACE } else { 0 })
        }
        Err(code) => {
            if code == NOSPACE && flags & APPEND == 0 {
                unsafe {
                    ptr::addr_of_mut!((*result).we_wordc).write(0);
                    ptr::addr_of_mut!((*result).we_wordv).write(ptr::null_mut());
                }
            }
            code
        }
    }
}
