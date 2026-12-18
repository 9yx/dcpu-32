//! File descriptor I/O for guest entry points.
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
use core::{ffi::CStr, ptr};
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
use crate::startup::Startup;
use dcpu32_user::{
    EBADF, ESPIPE, O_RDONLY, SEEK_CUR, close, lseek, open, read, write,
};
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
use dcpu32_user::{
    EINVAL, ENOMEM, allocator::Buffer,
    ffi::{LC_COLLATE, LC_MESSAGES, YESEXPR, collation_profile, locale_name_from_environment,
        locale_regex_case, locale_regex_class, nl_langinfo, select_environment_ctype, setlocale},
    regex::{CompileError, MatchOptions, Regex, Syntax},
};

const EIO: u32 = 5;

pub fn read_byte(fd: i32) -> Result<Option<u8>, u32> {
    // Leave subsequent bytes on the shared descriptor for the next reader.
    let mut byte = [0];
    read(fd, &mut byte).map(|count| (count != 0).then_some(byte[0]))
}

/// Return unused read-ahead bytes to the shared file offset when it is seekable.
pub fn rewind_unread(fd: i32, unread: usize) -> Result<(), u32> {
    if unread == 0 {
        return Ok(());
    }
    match lseek(fd, -(unread as i64), SEEK_CUR) {
        Ok(_) | Err(ESPIPE) => Ok(()),
        Err(error) => Err(error),
    }
}

/// The affirmative response in the C locale starts with y or Y.
pub fn read_confirmation() -> Result<bool, u32> {
    read_confirmation_from(0)
}

pub fn read_confirmation_from(fd: i32) -> Result<bool, u32> {
    let first = read_byte(fd)?;
    if !matches!(first, None | Some(b'\n')) {
        while !matches!(read_byte(fd)?, None | Some(b'\n')) {}
    }
    Ok(matches!(first, Some(b'y' | b'Y')))
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn select_pattern_locale(start: &Startup<'_>) {
    let _ = unsafe { select_environment_ctype() };
    if let Some(locale) = locale_name_from_environment(LC_COLLATE, |name| start.environment_value(name)) {
        unsafe { setlocale(LC_COLLATE, locale.as_ptr()) };
    }
}

/// Read affirmative responses in the selected POSIX locale.
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub struct LocalizedConfirmation {
    affirmative: Regex,
    response: Buffer<u8>,
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
impl LocalizedConfirmation {
    pub fn from_environment(start: &Startup<'_>) -> Result<Self, u32> {
        select_pattern_locale(start);
        if let Some(locale) = locale_name_from_environment(LC_MESSAGES, |name| start.environment_value(name)) {
            unsafe { setlocale(LC_MESSAGES, locale.as_ptr()) };
        }
        // YESEXPR returns a NUL-terminated string owned by the locale.
        let pattern = unsafe { CStr::from_ptr(nl_langinfo(YESEXPR)) }.to_bytes();
        if pattern.is_empty() {
            return Err(EINVAL);
        }
        let collation = unsafe { collation_profile(ptr::null_mut()) }.pattern_record();
        let affirmative = Regex::compile_with_ctype(
            pattern, Syntax::Extended { minimal: false }, locale_regex_class,
            collation, locale_regex_case(), false,
        ).map_err(|error| match error {
            CompileError::Syntax(_) => EINVAL,
            CompileError::Space => ENOMEM,
        })?;
        Ok(Self { affirmative, response: Buffer::new() })
    }

    pub fn read_from(&mut self, fd: i32) -> Result<bool, u32> {
        self.response.truncate(0);
        loop {
            match read_byte(fd)? {
                None if self.response.is_empty() => return Ok(false),
                None | Some(b'\n') => break,
                Some(byte) => self.response.extend(&[byte])?,
            }
        }
        if self.response.contains(&0) {
            return Ok(false);
        }
        self.affirmative.matcher()?.is_match(&self.response, MatchOptions::default())
    }
}

pub fn write_all(fd: i32, mut bytes: &[u8]) -> Result<(), u32> {
    while !bytes.is_empty() {
        let n = write(fd, bytes)?;
        if n == 0 {
            return Err(EIO);
        }
        bytes = &bytes[n..];
    }
    Ok(())
}

#[cfg(target_arch = "aarch64")]
pub fn check_tablet_path(file: &[u8]) -> Result<(), u32> {
    // A console command must reach EOF without consuming the event stream
    // or opening an endless device. Keep streamed inputs within the two file trees.
    if file.strip_prefix(b"/tmp/").or_else(|| file.strip_prefix(b"/data/"))
        .is_none_or(|name| name.split(|&b| b == b'/').any(|part| matches!(part, b"" | b"." | b".."))) {
        return Err(dcpu32_user::EACCES);
    }
    Ok(())
}

pub fn input<T>(file: &[u8], mut read: impl FnMut(i32) -> Result<T, u32>) -> Result<T, u32> {
    if file == b"-" {
        return read(0);
    }
    #[cfg(target_arch = "aarch64")]
    check_tablet_path(file)?;
    #[cfg(target_arch = "aarch64")]
    let fd = open(file, O_RDONLY | dcpu32_user::O_NONBLOCK | dcpu32_user::O_NOFOLLOW)?;
    #[cfg(target_arch = "dcpu32")]
    let fd = open(file, O_RDONLY)?;
    let result = read(fd);
    let closed = close(fd);
    result.and_then(|value| closed.map(|()| value))
}

pub fn input_pair<T>(left: &[u8], right: &[u8], mut read: impl FnMut(i32, i32) -> Result<T, u32>) -> Result<T, u32> {
    input(left, |left| input(right, |right| {
        // Opening a pathname can reuse fd 0 when the inherited stdin is closed.
        if left == right {
            return Err(EBADF);
        }
        read(left, right)
    }))
}

/// Read one file and detect an oversized input even when the buffer fills.
pub fn read_bounded_file(path: &[u8], output: &mut [u8]) -> Result<Option<usize>, u32> {
    let fd = open(path, O_RDONLY)?;
    let result = read_bounded(fd, output);
    let closed = close(fd);
    result.and_then(|value| closed.map(|()| value))
}

pub(crate) fn read_bounded(fd: i32, output: &mut [u8]) -> Result<Option<usize>, u32> {
    let mut used = 0;
    while used < output.len() {
        let count = read(fd, &mut output[used..])?;
        if count == 0 {
            return Ok(Some(used));
        }
        used += count;
    }
    Ok((read(fd, &mut [0])? == 0).then_some(used))
}

pub fn diagnostic(program: &[u8], object: &[u8], message: &[u8]) {
    let _ = write_all(2, program);
    if !object.is_empty() {
        let _ = write_all(2, b": ");
        let _ = write_all(2, object);
    }
    let _ = write_all(2, b": ");
    let _ = write_all(2, message);
    let _ = write_all(2, b"\n");
}

pub fn number(mut n: u64, out: &mut [u8; 20]) -> &[u8] {
    let mut start = out.len();
    loop {
        start -= 1;
        out[start] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            return &out[start..];
        }
    }
}
