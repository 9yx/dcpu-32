use crate::{protocol::*, EIO};
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
use core::ffi::CStr;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
use crate::stat::{Timespec, UTIME_NOW};
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
use crate::posix_ipc::{call, call_words};
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
use dcpu32_os_abi::signal::RESTART_DEFERRED;

fn write_with(
    fd: i32,
    bytes: &[u8],
    cancel_flag: u32,
    mut call: impl FnMut(Message) -> Result<u32, u32>,
) -> Result<usize, u32> {
    let mut written = 0;
    loop {
        let n = INLINE.min(bytes.len() - written);
        let operation = WRITE | write_cancel_flag(cancel_flag, written);
        let mut words = [operation | ((n as u32) << 16), fd as u32, 0, 0];
        for (i, &byte) in bytes[written..written + n].iter().enumerate() {
            words[2 + i / 4] |= u32::from(byte) << ((i % 4) * 8);
        }
        let count = match call(words) {
            Ok(count) if count as usize <= n => count as usize,
            _ if written != 0 => return Ok(written),
            Ok(_) => return Err(EIO),
            Err(errno) => return Err(errno),
        };
        written += count;
        if count != n || written == bytes.len() {
            return Ok(written);
        }
    }
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub(crate) fn restart_deferred<T>(mut attempt: impl FnMut() -> Result<T, u32>) -> Result<T, u32> {
    loop {
        match attempt() {
            Err(RESTART_DEFERRED) => (),
            result => return result,
        }
    }
}

pub(crate) fn write_cancel_flag(initial: u32, written: usize) -> u32 {
    if initial != 0 && written != 0 { IO_WITH_PROGRESS } else { initial }
}

// The tablet has one caller, no pthread cancellation and no vector grants.
#[cfg(all(target_arch = "aarch64", target_os = "none"))]
pub fn write(fd: i32, bytes: &[u8]) -> Result<usize, u32> {
    // A device write is one record, even when it exceeds the inline message.
    if bytes.len() > INLINE && bytes.len() <= dcpu32_os_abi::IO_BUFFER_MAX {
        match crate::transport::write_block(fd, bytes) {
            Ok(n) if n > bytes.len() => return Err(EIO),
            Err(crate::ENOTSUP) => (), // Inline-only streams, including FIFOs.
            result => return result,
        }
    }
    write_with(fd, bytes, 0, call_deferred)
}

#[cfg(all(target_arch = "aarch64", target_os = "none"))]
pub fn read(fd: i32, bytes: &mut [u8]) -> Result<usize, u32> {
    if fd == 0 && crate::ffi::running_command() {
        // Inline reads of eight bytes on fd 0 are reserved for the console event loop.
        let kind = fstat(fd)?.st_mode & crate::stat::S_IFMT;
        if kind == crate::stat::S_IFIFO {
            return read_inline(fd,bytes.len(),0,|at,part|bytes[at..at+part.len()].copy_from_slice(part));
        }
        if kind != crate::stat::S_IFREG {
            return Err(crate::EBADF);
        }
        let count = bytes.len().min(4096);
        return crate::transport::read_block(fd, &mut bytes[..count]);
    }
    read_inline(fd, bytes.len(), 0, |at, part| {
        bytes[at..at + part.len()].copy_from_slice(part);
    })
}

#[cfg(all(target_arch = "aarch64", target_os = "none"))]
pub fn open_mode(path: &[u8], flags: u32, mode: u32) -> Result<i32, u32> {
    open_mode_request(path, flags, mode, 0)
}

#[cfg(target_arch = "dcpu32")]
pub fn write(fd: i32, bytes: &[u8]) -> Result<usize, u32> {
    crate::pthread::cancellation::pthread_testcancel();
    crate::pthread::cancellation::checkpoint_io(write_with_cancellation(fd, bytes, CANCELLABLE_IO))
}

#[cfg(target_arch = "dcpu32")]
pub(crate) fn write_with_cancellation(fd: i32, bytes: &[u8], cancel_flag: u32) -> Result<usize, u32> {
    // A deferred write can be the final message of a multipart upload.
    // Retrying the whole attempt is safe only before any bytes were written.
    restart_deferred(|| write_once(fd, bytes, cancel_flag))
}

#[cfg(target_arch = "dcpu32")]
fn write_once(fd: i32, bytes: &[u8], cancel_flag: u32) -> Result<usize, u32> {
    if bytes.len() <= INLINE {
        return write_with(fd, bytes, cancel_flag, call_deferred);
    }
    if bytes.len() > dcpu32_os_abi::IO_BUFFER_MAX {
        let vector = crate::uio::IoVec { iov_base: bytes.as_ptr().cast_mut().cast(), iov_len: bytes.len() };
        // A vector grant preserves the full request, including the append and file-size limits.
        match unsafe { crate::uio::write_raw_with_cancellation(fd, &vector, 1, cancel_flag) } {
            Err(crate::ENOTSUP) => (),
            result => return result,
        }
    }
    let input = &bytes[..bytes.len().min(dcpu32_os_abi::IO_BUFFER_MAX)];
    let capped = if bytes.len() > input.len() { (SOCKET_SEND_CAPPED as u32) << 16 } else { 0 };
    let result = crate::posix_ipc::call_posix_deferred(dcpu32_os_abi::CALL_READ_BUFFER, [
        WRITE_FILE_BUFFER | capped | cancel_flag, fd as u32, input.as_ptr() as u32, input.len() as u32,
    ]).map(|words| words[1] as usize);
    match result {
        Ok(count) if count <= input.len() => return Ok(count),
        Ok(_) => return Err(EIO),
        Err(crate::ENOTSUP) => (),
        Err(errno) => return Err(errno),
    }
    let block = crate::PIPE_BUF;
    let large = u32::from(bytes.len() > block);
    let begin = |n: usize| call([PIPE_WRITE_BEGIN | ((n as u32) << 16), fd as u32, large, 0]);
    match begin(block.min(bytes.len()))? {
        0 => return write_with(fd, bytes, cancel_flag, call_deferred),
        1 => (),
        _ => return Err(EIO),
    }
    let mut written = 0;
    for part in bytes.chunks(block) {
        let operation = PIPE_WRITE_CHUNK | write_cancel_flag(cancel_flag, written);
        let result = if written == 0 {
            chunks_with(operation, part, call_deferred)
        } else {
            begin(part.len()).and_then(|kind| {
                if kind != 1 {
                    return Err(EIO);
                }
                chunks_with(operation, part, call_deferred)
            })
        };
        match result {
            Ok(n) if (1..=part.len()).contains(&(n as usize)) => {
                written += n as usize;
                if n as usize != part.len() {
                    return Ok(written);
                }
            }
            _ if written != 0 => return Ok(written),
            Ok(_) => return Err(EIO),
            Err(errno) => return Err(errno),
        }
    }
    Ok(written)
}

#[cfg(target_arch = "dcpu32")]
pub fn read(fd: i32, bytes: &mut [u8]) -> Result<usize, u32> {
    crate::pthread::cancellation::pthread_testcancel();
    crate::pthread::cancellation::checkpoint_io(unsafe {
        read_into(fd, bytes.as_mut_ptr(), bytes.len(), CANCELLABLE_IO)
    })
}

/// Read one byte while temporarily applying the calling thread's signal mask.
#[cfg(target_arch = "dcpu32")]
pub fn read_byte_with_sigmask(fd: i32, mask: crate::signal::SigSet) -> Result<Option<u8>, u32> {
    crate::pthread::cancellation::pthread_testcancel();
    restart_deferred(|| {
        let [_, count, data, _] = crate::transport::masked_call_words(
            [READ | CANCELLABLE_IO | (1 << 16), fd as u32, 0, 0], mask,
        )?;
        match count & !(READ_REGULAR | READ_PIPE) {
            0 => Ok(None),
            1 => Ok(Some(data as u8)),
            _ => Err(EIO),
        }
    })
}

#[cfg(target_arch = "dcpu32")]
pub(crate) fn read_uncancellable(fd: i32, bytes: &mut [u8]) -> Result<usize, u32> {
    unsafe { read_into(fd, bytes.as_mut_ptr(), bytes.len(), 0) }
}

#[cfg(all(target_arch = "aarch64", target_os = "none"))]
pub(crate) fn read_uncancellable(fd:i32,bytes:&mut [u8])->Result<usize,u32>{
    read(fd,bytes)
}

#[cfg(all(target_arch = "aarch64", target_os = "none"))]
pub fn pread(fd:i32,bytes:&mut [u8],offset:i64)->Result<usize,u32>{
    let size=bytes.len().min(dcpu32_os_abi::IO_BUFFER_MAX);
    let mut header=[0;PREAD_HEADER];
    header[..4].copy_from_slice(&fd.to_le_bytes());
    header[4..8].copy_from_slice(&(size as u32).to_le_bytes());
    header[8..].copy_from_slice(&offset.to_le_bytes());
    crate::transport::transfer(PREAD_BUFFER,PREAD_HEADER as u32,&header,&mut bytes[..size])
}

#[cfg(all(target_arch = "aarch64", target_os = "none"))]
pub fn pwrite(fd:i32,bytes:&[u8],offset:i64)->Result<usize,u32>{
    let mut request=[0;dcpu32_os_abi::IO_BUFFER_MAX];
    let size=bytes.len().min(request.len()-PWRITE_HEADER)+PWRITE_HEADER;
    request[..PWRITE_HEADER].copy_from_slice(&offset.to_le_bytes());
    request[PWRITE_HEADER..size].copy_from_slice(&bytes[..size-PWRITE_HEADER]);
    crate::transport::call_read_buffer(PWRITE_BUFFER,fd as u32,&request[..size])
}

/// Read at an absolute offset without changing the open description's cursor.
#[cfg(target_arch = "dcpu32")]
pub fn pread(fd: i32, bytes: &mut [u8], offset: i64) -> Result<usize, u32> {
    unsafe { pread_into(fd, bytes.as_mut_ptr(), bytes.len(), offset) }
}

/// The destination must be writable for len bytes and may be uninitialized.
#[cfg(target_arch = "dcpu32")]
pub(crate) unsafe fn pread_into(fd: i32, buffer: *mut u8, len: usize, offset: i64) -> Result<usize, u32> {
    let vector = crate::uio::IoVec { iov_base: buffer.cast(), iov_len: len };
    unsafe { crate::uio::positioned_raw(fd, &vector, 1, offset, false) }
}

/// Write at an absolute offset without changing the open description's cursor.
#[cfg(target_arch = "dcpu32")]
pub fn pwrite(fd: i32, bytes: &[u8], offset: i64) -> Result<usize, u32> {
    let vector = crate::uio::IoVec { iov_base: bytes.as_ptr().cast_mut().cast(), iov_len: bytes.len() };
    unsafe { crate::uio::positioned_raw(fd, &vector, 1, offset, true) }
}

/// Reads a batch of directory entries. Returns the number of entries,
/// or zero at the end. The buffer must hold at least one entry.
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn read_dir(fd: i32, entries: &mut [crate::dirent::DirEntry], flags: u32) -> Result<usize, u32> {
    use crate::dirent::DIRENT_BYTES;
    let count = unsafe {
        getdents_into(fd, entries.as_mut_ptr().cast(), core::mem::size_of_val(entries), flags)
    }?;
    Ok(count / DIRENT_BYTES)
}

/// The destination must be writable for the duration of the call.
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub(crate) unsafe fn getdents_into(fd: i32, buffer: *mut u8, len: usize, flags: u32) -> Result<usize, u32> {
    use crate::dirent::{DIRENT_BYTES, DT_FORCE_TYPE};
    if len < DIRENT_BYTES || flags & !DT_FORCE_TYPE != 0 {
        return Err(crate::EINVAL);
    }
    let size = len.min(dcpu32_os_abi::IO_BUFFER_MAX);
    let count = unsafe { crate::transport::call_buffer(GETDENTS_WIDE | (flags << 16), fd, buffer, size) }?;
    if count > size || count % DIRENT_BYTES != 0 {
        return Err(EIO);
    }
    Ok(count)
}

/// Safety: the buffer must be writable for len bytes for the duration of the
/// call. The destination may contain uninitialized storage. Cancellation
/// returns to the caller so it can release any resources before exiting.
#[cfg(target_arch = "dcpu32")]
pub(crate) unsafe fn read_into(
    fd: i32, buffer: *mut u8, len: usize, cancel_flag: u32,
) -> Result<usize, u32> {
    if len > dcpu32_os_abi::IO_BUFFER_MAX {
        let vector = crate::uio::IoVec { iov_base: buffer.cast(), iov_len: len };
        // Keep the entire request on one open-description offset transaction.
        match unsafe { crate::uio::read_raw_with_cancellation(fd, &vector, 1, cancel_flag) } {
            Ok(count) if count <= len => return Ok(count),
            Ok(_) => return Err(EIO),
            Err(crate::ENOTSUP) => (),
            Err(errno) => return Err(errno),
        }
    }
    if len > INLINE {
        let mut done = 0;
        loop {
            let size = (len - done).min(dcpu32_os_abi::IO_BUFFER_MAX);
            let operation = if done == 0 { READ_BUFFER | cancel_flag } else { READ_BUFFER };
            let result = restart_deferred(|| {
                crate::posix_ipc::call_posix_deferred(dcpu32_os_abi::CALL_WRITE_BUFFER, [
                    operation, fd as u32, buffer.wrapping_add(done) as u32, size as u32,
                ]).map(|words| words[1] as usize)
            });
            let count = match result {
                Ok(result) if result & READ_PIPE as usize != 0 => {
                    let count = result & !(READ_PIPE as usize);
                    return if count <= size { Ok(done + count) } else { Err(EIO) };
                }
                Ok(count) if count <= size => count,
                Err(crate::ENOTSUP) if done == 0 => break,
                _ if done != 0 => return Ok(done),
                Err(errno) => return Err(errno),
                Ok(_) => return Err(EIO),
            };
            done += count;
            if done == len || count != size {
                return Ok(done);
            }
        }
    }
    restart_deferred(|| {
        read_inline(fd, len, cancel_flag, |start, part| {
            unsafe { core::ptr::copy_nonoverlapping(part.as_ptr(), buffer.add(start), part.len()) };
        })
    })
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
fn read_inline(fd: i32, len: usize, cancel_flag: u32, mut copy: impl FnMut(usize, &[u8])) -> Result<usize, u32> {
    let mut done = 0;
    let mut operation = READ;
    loop {
        let size = INLINE.min(len - done);
        let flag = if done == 0 { cancel_flag } else { 0 };
        let [_, result, lo, hi] = match crate::posix_ipc::call_posix_deferred(
            1, [operation | flag | ((size as u32) << 16), fd as u32, 0, 0],
        ) {
            Ok(reply) => reply,
            Err(_) if done != 0 => return Ok(done),
            Err(errno) => return Err(errno),
        };
        let count = (result & !(READ_REGULAR | READ_PIPE)) as usize;
        if count > size {
            return if done == 0 { Err(EIO) } else { Ok(done) };
        }
        if count != 0 {
            let mut data = [0; INLINE];
            data[..4].copy_from_slice(&lo.to_le_bytes());
            data[4..].copy_from_slice(&hi.to_le_bytes());
            copy(done, &data[..count]);
        }
        done += count;
        if done == len || count != size || result & (READ_REGULAR | READ_PIPE) == 0 {
            return Ok(done);
        }
        if result & READ_PIPE != 0 {
            operation = PIPE_READ_MORE;
        }
    }
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn tcgetpgrp(fd: i32) -> Result<i32, u32> {
    call([TCGETPGRP, fd as u32, 0, 0]).map(|group| group as i32)
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn tcgetsid(fd: i32) -> Result<i32, u32> {
    call([TCGETSID, fd as u32, 0, 0]).map(|session| session as i32)
}

/// Name of the process's controlling terminal, independent of open descriptors.
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn ctermid() -> Result<&'static CStr, u32> {
    let device = call([CTERMID, 0, 0, 0]);
    #[cfg(all(target_arch = "aarch64", target_os = "none"))]
    if device == Err(crate::ENOSYS) && crate::getsid(0)? == 1 {
        // The tablet has one boot console and no PTY controller. Require
        // a real console descriptor when the session port is unavailable.
        for fd in 0..3 {
            if call([TTYNAME, fd, 0, 0]) == Ok(crate::terminal::TTY_RDEV) {
                return decode_terminal_path(crate::terminal::TTY_RDEV);
            }
        }
        return Err(crate::ENOTTY);
    }
    device.and_then(decode_terminal_path)
}

/// Write the NUL-terminated name of the terminal associated with an open descriptor.
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn ttyname(fd: i32, output: &mut [u8]) -> Result<&CStr, u32> {
    let device = call([TTYNAME, fd as u32, 0, 0])?;
    if let Some(slave) = crate::pty::PtyId::from_slave_device(device) {
        return slave.slave_path(output);
    }
    let path = if device == crate::pty::MASTER_DEVICE
        || crate::pty::PtyId::from_master_device(device).is_some()
    {
        c"/dev/ptmx"
    } else {
        decode_terminal_path(device)?
    };
    let bytes = path.to_bytes_with_nul();
    let output = output.get_mut(..bytes.len()).ok_or(crate::ERANGE)?;
    output.copy_from_slice(bytes);
    CStr::from_bytes_with_nul(output).map_err(|_| EIO)
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
fn decode_terminal_path(device: u32) -> Result<&'static CStr, u32> {
    crate::terminal::TerminalDevice::from_rdev(device).map(terminal_path).ok_or(EIO)
}

#[cfg(target_arch = "dcpu32")]
pub fn terminal_queue_status(fd: i32) -> Result<crate::termios::TerminalQueueStatus, u32> {
    read_terminal_queue_status(fd, false)
}

#[cfg(target_arch = "dcpu32")]
pub fn terminal_take_queue_status(fd: i32) -> Result<crate::termios::TerminalQueueStatus, u32> {
    read_terminal_queue_status(fd, true)
}

#[cfg(target_arch = "dcpu32")]
fn read_terminal_queue_status(fd: i32, acknowledge_errors: bool) -> Result<crate::termios::TerminalQueueStatus, u32> {
    let [_, input_bytes, output_bytes, flags] = call_words([
        TERMINAL_QUEUE_STATUS, fd as u32, u32::from(acknowledge_errors), 0,
    ])?;
    Ok(crate::termios::TerminalQueueStatus {
        input_bytes,
        output_bytes,
        output_stopped: flags & 1 != 0,
        input_throttled: flags & 2 != 0,
        overrun: flags & 4 != 0,
        framing_error: flags & 8 != 0,
        parity_error: flags & 16 != 0,
    })
}

#[cfg(target_arch = "dcpu32")]
pub fn terminal_priority_byte(fd: i32, byte: u8) -> Result<(), u32> {
    call([TERMINAL_PRIORITY_BYTE, fd as u32, u32::from(byte), 0]).map(|_| ())
}

#[cfg(target_arch = "dcpu32")]
pub fn terminal_set_break(fd: i32, asserted: bool) -> Result<(), u32> {
    call([TERMINAL_SET_BREAK, fd as u32, u32::from(asserted), 0]).map(|_| ())
}

#[cfg(target_arch = "dcpu32")]
pub fn terminal_set_modem_line(
    fd: i32,
    line: crate::termios::TerminalOutputLine,
    asserted: bool,
) -> Result<(), u32> {
    use crate::termios::TerminalOutputLine;
    let selector = match line {
        TerminalOutputLine::Dtr => 0,
        TerminalOutputLine::Rts => 1,
        TerminalOutputLine::Break => return terminal_set_break(fd, asserted),
    };
    call([TERMINAL_SET_MODEM_LINE, fd as u32, u32::from(asserted), selector]).map(|_| ())
}

#[cfg(target_arch = "dcpu32")]
pub fn terminal_take_modem_status(fd: i32) -> Result<u32, u32> {
    terminal_event_snapshot(fd, true).map(|(modem, _)| modem)
}

#[cfg(target_arch = "dcpu32")]
pub fn terminal_event_snapshot(fd: i32, take_modem: bool) -> Result<(u32, u32), u32> {
    terminal_event_snapshot_with_char(fd, take_modem, None)
        .map(|(modem, received, _)| (modem, received))
}

#[cfg(target_arch = "dcpu32")]
pub fn terminal_event_snapshot_with_char(
    fd: i32,
    take_modem: bool,
    character: Option<u8>,
) -> Result<(u32, u32, u32), u32> {
    let [_, modem, received, matching] = call_words([
        TERMINAL_TAKE_MODEM_STATUS, fd as u32, u32::from(!take_modem),
        character.map_or(0, |byte| u32::from(byte) + 1),
    ])?;
    Ok((modem, received, matching))
}

#[cfg(target_arch = "dcpu32")]
pub fn terminal_input_handshake(
    fd: i32,
    lines: u8,
    resume_at: u32,
    stop_at: u32,
) -> Result<(), u32> {
    let header = TERMINAL_INPUT_HANDSHAKE | (u32::from(lines) << 16);
    call([header, fd as u32, resume_at, stop_at]).map(|_| ())
}

#[cfg(target_arch = "dcpu32")]
pub fn terminal_set_serial_attributes(
    fd: i32,
    attrs: &crate::termios::Termios,
    lines: u8,
    resume_at: u32,
    stop_at: u32,
    uart_configuration: u32,
) -> Result<(), u32> {
    use crate::termios::Termios;
    let mut buffer = [0; SERIAL_ATTRIBUTES_LEN];
    buffer[..Termios::WIRE_LEN].copy_from_slice(&attrs.to_wire());
    buffer[Termios::WIRE_LEN..Termios::WIRE_LEN + 4].copy_from_slice(&resume_at.to_le_bytes());
    buffer[Termios::WIRE_LEN + 4..LEGACY_SERIAL_ATTRIBUTES_LEN].copy_from_slice(&stop_at.to_le_bytes());
    buffer[LEGACY_SERIAL_ATTRIBUTES_LEN..].copy_from_slice(&uart_configuration.to_le_bytes());
    let header = TERMINAL_SET_SERIAL_ATTRIBUTES | (u32::from(lines) << 16);
    crate::transport::call_read_buffer(header, fd as u32, &buffer).map(|_| ())
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn tcgetwinsize(fd: i32) -> Result<crate::termios::WinSize, u32> {
    call([TCGETWINSIZE, fd as u32, 0, 0]).map(crate::termios::WinSize::decode)
}

#[cfg(target_arch = "dcpu32")]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct TerminalOutputState {
    pub device: u64,
    pub generation: u32,
}

#[cfg(target_arch = "dcpu32")]
pub(crate) fn terminal_output_state(fd: i32) -> Result<TerminalOutputState, u32> {
    let [_, lo, hi, generation] = call_words([TERMINAL_OUTPUT_STATE, fd as u32, 0, 0])?;
    Ok(TerminalOutputState { device: u64::from(lo) | (u64::from(hi) << 32), generation })
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn tcsetwinsize(fd: i32, size: &crate::termios::WinSize) -> Result<(), u32> {
    call([TCSETWINSIZE, fd as u32, size.encode(), 0]).map(|_| ())
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn isatty(fd: i32) -> Result<bool, u32> {
    match call([TCGETATTR, fd as u32, 0, 0]) {
        Ok(_) => Ok(true),
        Err(crate::ENOTTY) => Ok(false),
        Err(errno) => Err(errno),
    }
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn tcsetpgrp(fd: i32, group: i32) -> Result<(), u32> {
    call([TCSETPGRP, fd as u32, group as u32, 0]).map(|_| ())
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn tcgetattr(fd: i32) -> Result<crate::termios::Termios, u32> {
    use crate::termios::Termios;
    let mut bytes = [0; Termios::WIRE_LEN];
    let mut read = |features| {
        let count = unsafe {
            crate::transport::call_buffer(TCGETATTR_BUFFER | TERMIOS_ECHOCTL | features, fd, bytes.as_mut_ptr(), bytes.len())
        }?;
        if count != bytes.len() {
            return Err(EIO);
        }
        Ok(Termios::from_wire(bytes))
    };
    match read(TERMIOS_SPEED) {
        Err(crate::EINVAL) => read(0).map(|attrs| Termios { c_cflag: Termios::INITIAL.c_cflag, ..attrs }),
        result => result,
    }
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn tcsetattr(fd: i32, action: u32, attrs: &crate::termios::Termios) -> Result<(), u32> {
    use crate::termios::{Termios, TCSADRAIN, TCSAFLUSH, TCSANOW};
    if !matches!(action, TCSANOW | TCSADRAIN | TCSAFLUSH) {
        return Err(crate::EINVAL);
    }
    let applied = attrs.apply_speeds()?.supported();
    let header = TCSETATTR_BUFFER | TERMIOS_ECHOCTL | action << 16;
    let set = |features| crate::transport::call_read_buffer(header | features, fd as u32, &attrs.to_wire()).map(|_| ());
    match set(TERMIOS_SPEED) {
        Err(crate::EINVAL) if applied.c_cflag == Termios::INITIAL.c_cflag => set(0),
        result => result,
    }
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn tcflush(fd: i32, queue_selector: u32) -> Result<(), u32> {
    call([TCFLUSH, fd as u32, queue_selector, 0]).map(|_| ())
}

#[cfg(target_arch = "dcpu32")]
pub fn tcdrain(fd: i32) -> Result<(), u32> {
    crate::pthread::cancellation::pthread_testcancel();
    call([TCDRAIN | CANCELLABLE_IO, fd as u32, 0, 0]).map(|_| ())
}

#[cfg(target_arch = "dcpu32")]
pub fn tcsendbreak(fd: i32, duration: i32) -> Result<(), u32> {
    call([TCSENDBREAK, fd as u32, duration as u32, 0]).map(|_| ())
}

#[cfg(target_arch = "dcpu32")]
pub fn tcflow(fd: i32, action: u32) -> Result<(), u32> {
    restart_deferred(|| call([TCFLOW, fd as u32, action, 0])).map(|_| ())
}

#[cfg(target_arch = "dcpu32")]
pub fn fork() -> Result<i32, u32> {
    fork_with_flags(0)
}

#[cfg(target_arch = "dcpu32")]
pub(crate) fn fork_with_flags(flags:u32) -> Result<i32,u32> {
    let pid = call([FORK, flags, 0, 0])?;
    if pid == 0 {
        crate::ffi::reset_system_in_child();
        crate::ffi::reset_stream_locks_in_child();
        crate::ffi::reset_random_lock_in_child();
        crate::ffi::reset_crypt_lock_in_child();
        crate::ffi::reset_syslog_lock_in_child();
        crate::ffi::reset_catalog_lock_in_child();
        crate::ffi::reset_iconv_lock_in_child();
        crate::dynamic::registry::reset_in_child();
        crate::ffi::reset_gettext_lock_in_child();
        crate::ffi::reset_locale_lock_in_child();
        crate::ffi::reset_zone_lock_in_child();
        crate::ffi::reset_utmpx_lock_in_child();
        crate::ffi::reset_timer_threads_in_child();
        crate::aio::reset_in_child();
        crate::pthread::once::after_fork();
    }
    Ok(pid as i32)
}

#[cfg(all(target_arch = "aarch64", target_os = "none"))]
pub fn getpid() -> Result<u32, u32> { call([GETPID, 0, 0, 0]) }

#[cfg(target_arch = "dcpu32")]
pub fn getpid() -> Result<u32, u32> {
    let reply = crate::transport::invoke(dcpu32_os_abi::process::CURRENT_PROCESS_ID, 0, [0; 4]);
    match (reply.status, reply.words[0]) {
        (0, pid) => Ok(pid),
        (_, 0) => call([GETPID, 0, 0, 0]), // Older kernels return no errno for an unknown trap.
        (_, error) => Err(error),
    }
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn getuid() -> Result<u32, u32> {
    call([GETUID, 0, 0, 0])
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn geteuid() -> Result<u32, u32> {
    call([GETEUID, 0, 0, 0])
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn getgid() -> Result<u32, u32> {
    call([GETGID, 0, 0, 0])
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn getegid() -> Result<u32, u32> {
    call([GETEGID, 0, 0, 0])
}

/// Real, effective and saved user IDs from a single POSIX service reply.
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn getresuid() -> Result<[u32; 3], u32> {
    call_words([GETRESUID, 0, 0, 0]).map(|[_, real, effective, saved]| [real, effective, saved])
}

/// Real, effective and saved group IDs from a single POSIX service reply.
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn getresgid() -> Result<[u32; 3], u32> {
    call_words([GETRESGID, 0, 0, 0]).map(|[_, real, effective, saved]| [real, effective, saved])
}

/// Set the user IDs together. Pass `u32::MAX` to preserve an ID.
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn setresuid(real: u32, effective: u32, saved: u32) -> Result<(), u32> {
    call([SETRESUID, real, effective, saved]).map(|_| ())
}

/// Set the group IDs together. Pass `u32::MAX` to preserve an ID.
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn setresgid(real: u32, effective: u32, saved: u32) -> Result<(), u32> {
    call([SETRESGID, real, effective, saved]).map(|_| ())
}

/// Set the real and effective UID. Pass `u32::MAX` to preserve an ID.
#[cfg(target_arch = "dcpu32")]
pub fn setreuid(real: u32, effective: u32) -> Result<(), u32> {
    call([SETREUID, real, effective, 0]).map(|_| ())
}

/// Set the real and effective GID. Pass `u32::MAX` to preserve an ID.
#[cfg(target_arch = "dcpu32")]
pub fn setregid(real: u32, effective: u32) -> Result<(), u32> {
    call([SETREGID, real, effective, 0]).map(|_| ())
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub(crate) fn startup_ids_match() -> Result<bool, u32> {
    match call([STARTUP_IDS_MATCH, 0, 0, 0])? {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(EIO),
    }
}

#[cfg(target_arch = "dcpu32")]
pub fn setuid(uid: u32) -> Result<(), u32> {
    call([SETUID, uid, 0, 0]).map(|_| ())
}

#[cfg(target_arch = "dcpu32")]
pub fn seteuid(uid: u32) -> Result<(), u32> {
    call([SETEUID, uid, 0, 0]).map(|_| ())
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn setgid(gid: u32) -> Result<(), u32> {
    call([SETGID, gid, 0, 0]).map(|_| ())
}

#[cfg(target_arch = "dcpu32")]
pub fn setegid(gid: u32) -> Result<(), u32> {
    call([SETEGID, gid, 0, 0]).map(|_| ())
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn getgroups(groups: &mut [u32]) -> Result<usize, u32> {
    unsafe { getgroups_into(groups.as_mut_ptr(), groups.len()) }
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub(crate) unsafe fn getgroups_into(groups: *mut u32, capacity: usize) -> Result<usize, u32> {
    if capacity == 0 {
        return Ok(call([GETGROUPS, 0, 0, 0])? as usize);
    }
    let limit = capacity.min(crate::NGROUPS_MAX);
    let count = unsafe { crate::transport::call_buffer(GETGROUPS, 0, groups.cast(), limit * 4) }?;
    if count > limit { Err(EIO) } else { Ok(count) }
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn setgroups(groups: &[u32]) -> Result<(), u32> {
    if groups.len() > crate::NGROUPS_MAX {
        return Err(crate::EINVAL);
    }
    if groups.is_empty() {
        return call([SETGROUPS, 0, 0, 0]).map(|_| ());
    }
    let mut bytes = [0; crate::NGROUPS_MAX * 4];
    for (word, id) in bytes.chunks_exact_mut(4).zip(groups) {
        word.copy_from_slice(&id.to_le_bytes());
    }
    crate::transport::call_read_buffer(SETGROUPS, 0, &bytes[..groups.len() * 4]).map(|_| ())
}

/// Read the process file creation mask without replacing it.
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn current_umask() -> Result<u32, u32> {
    call([UMASK_QUERY, 0, 0, 0])
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn umask(mask: u32) -> Result<u32, u32> {
    call([UMASK, mask, 0, 0])
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn chmod(path: &[u8], mode: u32) -> Result<(), u32> {
    fchmodat(crate::AT_FDCWD, path, mode, 0)
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn fchmod(fd: i32, mode: u32) -> Result<(), u32> {
    call([FCHMOD, fd as u32, mode, 0]).map(|_| ())
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn fchmodat(dirfd: i32, path: &[u8], mode: u32, flags: u32) -> Result<(), u32> {
    path_at(CHMODAT, dirfd, path, mode, flags).map(|_| ())
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn futimens(fd: i32, times: Option<[Timespec; 2]>) -> Result<(), u32> {
    send_file_times(FUTIMENS, fd, b"", times)
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn utimensat(dirfd: i32, path: &[u8], times: Option<[Timespec; 2]>, flags: u32) -> Result<(), u32> {
    if flags & !crate::AT_SYMLINK_NOFOLLOW != 0 {
        return Err(crate::EINVAL);
    }
    check_path(path)?;
    send_file_times(UTIMENSAT | (flags << 16), dirfd, path, times)
}

/// Set access and modification times with microsecond precision, following symlinks.
/// Without explicit times, set both to the current time.
#[cfg(target_arch = "dcpu32")]
pub fn utimes(path: &[u8], times: Option<[crate::select::Timeval; 2]>) -> Result<(), u32> {
    let times = match times {
        Some([access, modification]) => Some([access.timespec()?, modification.timespec()?]),
        None => None,
    };
    utimensat(crate::AT_FDCWD, path, times, 0)
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
fn send_file_times(op: u32, fd: i32, path: &[u8], times: Option<[Timespec; 2]>) -> Result<(), u32> {
    let mut request = [0; TIMES_HEADER + PATH_MAX - 1];
    let times = times.unwrap_or([Timespec::new(0, UTIME_NOW); 2]);
    for (wire, time) in request[..TIMES_HEADER].chunks_exact_mut(12).zip(times) {
        wire[..8].copy_from_slice(&time.tv_sec.to_le_bytes());
        wire[8..].copy_from_slice(&time.tv_nsec.to_le_bytes());
    }
    let total = TIMES_HEADER + path.len();
    request[TIMES_HEADER..total].copy_from_slice(path);
    crate::transport::call_read_buffer(op, fd as u32, &request[..total]).map(|_| ())
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn access(path: &[u8], mode: u32) -> Result<(), u32> {
    faccessat(crate::AT_FDCWD, path, mode, 0)
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn faccessat(dirfd: i32, path: &[u8], mode: u32, flags: u32) -> Result<(), u32> {
    path_at(FACCESSAT, dirfd, path, mode, flags).map(|_| ())
}

#[cfg(target_arch = "dcpu32")]
pub fn chown(path: &[u8], uid: u32, gid: u32) -> Result<(), u32> {
    fchownat(crate::AT_FDCWD, path, uid, gid, 0)
}

#[cfg(target_arch = "dcpu32")]
pub fn lchown(path: &[u8], uid: u32, gid: u32) -> Result<(), u32> {
    fchownat(crate::AT_FDCWD, path, uid, gid, crate::AT_SYMLINK_NOFOLLOW)
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn fchown(fd: i32, uid: u32, gid: u32) -> Result<(), u32> {
    call([FCHOWN, fd as u32, uid, gid]).map(|_| ())
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn fchownat(dirfd: i32, path: &[u8], uid: u32, gid: u32, flags: u32) -> Result<(), u32> {
    if flags & !crate::AT_SYMLINK_NOFOLLOW != 0 {
        return Err(crate::EINVAL);
    }
    path_at(FCHOWNAT | (flags << 16), dirfd, path, uid, gid).map(|_| ())
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn close(fd: i32) -> Result<(), u32> {
    call([CLOSE, fd as u32, 0, 0]).map(|_| ())
}

/// Closing a descriptor completes before a caught signal is delivered.
#[cfg(target_arch = "dcpu32")]
pub const POSIX_CLOSE_RESTART: i32 = 0;

/// Close the descriptor even if `flags` is invalid.
#[cfg(target_arch = "dcpu32")]
pub fn posix_close(fd: i32, flags: i32) -> Result<(), u32> {
    close(fd)?;
    if flags == POSIX_CLOSE_RESTART { Ok(()) } else { Err(crate::EINVAL) }
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn pipe() -> Result<(i32, i32), u32> {
    pipe2(0)
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn pipe2(flags: u32) -> Result<(i32, i32), u32> {
    let [_, read, write, _] = call_words([PIPE, flags, 0, 0])?;
    Ok((read as i32, write as i32))
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn dup(fd: i32) -> Result<i32, u32> {
    call([DUP, fd as u32, 0, 0]).map(|fd| fd as i32)
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn dup2(fd: i32, target: i32) -> Result<i32, u32> {
    call([DUP2, fd as u32, target as u32, 0]).map(|fd| fd as i32)
}

#[cfg(target_arch = "dcpu32")]
pub fn dup3(fd: i32, target: i32, flags: u32) -> Result<i32, u32> {
    call([DUP3, fd as u32, target as u32, flags]).map(|fd| fd as i32)
}

/// Use arg=0 for F_GETFD and F_GETFL.
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn fcntl(fd: i32, command: u32, arg: u32) -> Result<i32, u32> {
    call([FCNTL, fd as u32, command, arg]).map(|value| value as i32)
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn open(path: &[u8], flags: u32) -> Result<i32, u32> {
    open_mode(path, flags, 0o666)
}

#[cfg(target_arch = "dcpu32")]
pub fn open_mode(path: &[u8], flags: u32, mode: u32) -> Result<i32, u32> {
    crate::pthread::cancellation::pthread_testcancel();
    crate::pthread::cancellation::checkpoint_io(open_mode_request(path, flags, mode, CANCELLABLE_IO))
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub(crate) fn open_internal(path: &[u8], flags: u32) -> Result<i32, u32> {
    open_mode_internal(path, flags, 0o666)
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub(crate) fn open_mode_internal(path: &[u8], flags: u32, mode: u32) -> Result<i32, u32> {
    open_mode_request(path, flags, mode, 0)
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub(crate) fn open_mode_request(path: &[u8], flags: u32, mode: u32, cancel_flag: u32) -> Result<i32, u32> {
    restart_deferred(|| {
        begin_path(OPEN_BEGIN, path, flags, mode)?;
        chunks_with(OPEN_CHUNK | cancel_flag, path, call_deferred).map(|fd| fd as i32)
    })
}

#[cfg(all(target_arch = "aarch64", target_os = "none"))]
pub fn openat(dirfd: i32, path: &[u8], flags: u32, mode: u32) -> Result<i32, u32> {
    openat_request(dirfd, path, flags, mode, 0)
}

#[cfg(target_arch = "dcpu32")]
pub fn openat(dirfd: i32, path: &[u8], flags: u32, mode: u32) -> Result<i32, u32> {
    crate::pthread::cancellation::pthread_testcancel();
    openat_request(dirfd, path, flags, mode, CANCELLABLE_IO)
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub(crate) fn openat_internal(dirfd: i32, path: &[u8], flags: u32, mode: u32) -> Result<i32, u32> {
    openat_request(dirfd, path, flags, mode, 0)
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub(crate) fn openat_request(
    dirfd: i32, path: &[u8], flags: u32, mode: u32, cancel_flag: u32,
) -> Result<i32, u32> {
    restart_deferred(|| path_at(OPENAT | cancel_flag, dirfd, path, flags, mode).map(|fd| fd as i32))
}

#[cfg(target_arch = "dcpu32")]
pub fn shm_open(name: &[u8], flags: u32, mode: u32) -> Result<i32, u32> {
    crate::pathname::named_object_name(name)?;
    path_at(SHM_OPEN, crate::AT_FDCWD, name, flags, mode).map(|fd| fd as i32)
}

#[cfg(target_arch = "dcpu32")]
pub fn shm_unlink(name: &[u8]) -> Result<(), u32> {
    crate::pathname::named_object_name(name)?;
    path_at(SHM_UNLINK, crate::AT_FDCWD, name, 0, 0).map(|_| ())
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn stat(path: &[u8]) -> Result<crate::stat::Stat, u32> {
    stage_inspection_path(path)?;
    stat_result(STAT_FETCH, 0)
}

#[cfg(target_arch = "dcpu32")]
pub(crate) fn stat_identity(path: &[u8]) -> Result<(u32, u64), u32> {
    if path.is_empty() {
        return Err(crate::ENOENT);
    }
    stage_inspection_path(path)?;
    let stat = stat_result(STAT_FETCH | (STAT_IDENTITY << 16), 0)?;
    Ok((stat.st_dev, stat.st_ino))
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn fstat(fd: i32) -> Result<crate::stat::Stat, u32> {
    stat_result(FSTAT, fd)
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn statvfs(path: &[u8]) -> Result<crate::statvfs::StatVfs, u32> {
    stage_inspection_path(path)?;
    statvfs_result(STATVFS_FETCH, 0)
}

#[cfg(target_arch = "dcpu32")]
pub fn fstatvfs(fd: i32) -> Result<crate::statvfs::StatVfs, u32> {
    statvfs_result(FSTATVFS, fd)
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
fn statvfs_result(operation: u32, fd: i32) -> Result<crate::statvfs::StatVfs, u32> {
    let mut result = crate::statvfs::StatVfs::default();
    let status = unsafe {
        crate::transport::call_buffer(operation, fd, core::ptr::from_mut(&mut result).cast(),
                                      crate::statvfs::BYTES)
    }?;
    if status != 0 {
        return Err(EIO);
    }
    Ok(result)
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn fstatat(dirfd: i32, path: &[u8], flags: u32) -> Result<crate::stat::Stat, u32> {
    if flags & !crate::AT_SYMLINK_NOFOLLOW != 0 {
        return Err(crate::EINVAL);
    }
    stage_inspection_path(path)?;
    stat_result(FSTATAT_FETCH | (flags << 16), dirfd)
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn lstat(path: &[u8]) -> Result<crate::stat::Stat, u32> {
    fstatat(crate::AT_FDCWD, path, crate::AT_SYMLINK_NOFOLLOW)
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn readlink(path: &[u8], output: &mut [u8]) -> Result<usize, u32> {
    readlinkat(crate::AT_FDCWD, path, output)
}

/// Resolve an existing path, writing a NUL-terminated absolute name.
/// Returns the name without the terminator, or ERANGE if the output is short.
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn realpath<'a>(path: &[u8], output: &'a mut [u8]) -> Result<&'a [u8], u32> {
    canonical_path(path, output, REALPATH)
}

/// Resolve a path as in POSIX `realpath -E`, allowing a missing final component.
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn realpath_allow_missing<'a>(path: &[u8], output: &'a mut [u8]) -> Result<&'a [u8], u32> {
    canonical_path(path, output, REALPATH | REALPATH_ALLOW_MISSING)
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
fn canonical_path<'a>(path: &[u8], output: &'a mut [u8], operation: u32) -> Result<&'a [u8], u32> {
    let mut frame = [0; PATH_MAX];
    let length = canonical_frame(path, &mut frame, operation)?;
    let output = output.get_mut(..length).ok_or(crate::ERANGE)?;
    output.copy_from_slice(&frame[..length]);
    Ok(&output[..length - 1])
}

#[cfg(target_arch = "dcpu32")]
pub(crate) fn realpath_frame(path: &[u8], frame: &mut [u8; PATH_MAX]) -> Result<usize, u32> {
    canonical_frame(path, frame, REALPATH)
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
fn canonical_frame(path: &[u8], frame: &mut [u8; PATH_MAX], operation: u32) -> Result<usize, u32> {
    check_path(path)?;
    frame[..path.len()].copy_from_slice(path);
    let length = crate::transport::call_exchange_buffer(operation, frame, path.len())?;
    if !(2..=frame.len()).contains(&length)
        || frame[0] != b'/' || frame[length - 1] != 0 || frame[..length - 1].contains(&0)
    {
        return Err(EIO);
    }
    Ok(length)
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn readlinkat(dirfd: i32, path: &[u8], output: &mut [u8]) -> Result<usize, u32> {
    unsafe { readlink_into(dirfd, path, output.as_mut_ptr(), output.len()) }
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub(crate) unsafe fn readlink_into(
    dirfd: i32, path: &[u8], output: *mut u8, capacity: usize,
) -> Result<usize, u32> {
    stage_inspection_path(path)?;
    let size = capacity.min(PATH_MAX - 1);
    if size == 0 {
        call([READLINKAT_FETCH, dirfd as u32, 0, 0])?;
        return Ok(0);
    }
    let count = unsafe { crate::transport::call_buffer(READLINKAT_FETCH, dirfd, output, size) }?;
    if count > size { Err(EIO) } else { Ok(count) }
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub(crate) fn stage_inspection_path(path: &[u8]) -> Result<(), u32> {
    begin_path(STAT_BEGIN, path, 0, 0)?;
    chunks(STAT_PATH, path).map(|_| ())
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn ftruncate(fd: i32, length: i64) -> Result<(), u32> {
    call([FTRUNCATE, fd as u32, length as u32, ((length as u64) >> 32) as u32]).map(|_| ())
}

/// Pass an access-pattern hint for a byte range. A zero length covers the remainder.
#[cfg(target_arch = "dcpu32")]
pub fn posix_fadvise(fd: i32, offset: i64, length: i64, advice: i32) -> Result<(), u32> {
    let mut request = [0; FADVISE_BYTES];
    request[..8].copy_from_slice(&offset.to_le_bytes());
    request[8..16].copy_from_slice(&length.to_le_bytes());
    request[16..].copy_from_slice(&advice.to_le_bytes());
    crate::transport::call_read_buffer(FADVISE, fd as u32, &request).map(|_| ())
}

#[cfg(target_arch = "dcpu32")]
pub fn posix_fallocate(fd: i32, offset: i64, length: i64) -> Result<(), u32> {
    let mut request = [0; 16];
    request[..8].copy_from_slice(&offset.to_le_bytes());
    request[8..].copy_from_slice(&length.to_le_bytes());
    crate::transport::call_read_buffer(FALLOCATE, fd as u32, &request).map(|_| ())
}

#[cfg(target_arch = "dcpu32")]
pub fn truncate(path: &[u8], length: i64) -> Result<(), u32> {
    path_at(TRUNCATE, crate::AT_FDCWD, path, length as u32, ((length as u64) >> 32) as u32).map(|_| ())
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn fsync(fd: i32) -> Result<(), u32> {
    sync_file(fd, false)
}

#[cfg(target_arch = "dcpu32")]
pub fn fdatasync(fd: i32) -> Result<(), u32> {
    sync_file(fd, true)
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
fn sync_file(fd: i32, data_only: bool) -> Result<(), u32> {
    #[cfg(target_arch = "dcpu32")]
    crate::pthread::cancellation::pthread_testcancel();
    call([FSYNC, fd as u32, u32::from(data_only), 0]).map(|_| ())
}

/// Write pending guest filesystem changes and request a storage flush.
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn sync() -> Result<(), u32> {
    call([SYNC, 0, 0, 0]).map(|_| ())
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn unlink(path: &[u8]) -> Result<(), u32> {
    begin_path(UNLINK_BEGIN, path, 0, 0)?;
    chunks(UNLINK_PATH, path).map(|_| ())
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn mkdir(path: &[u8], mode: u32) -> Result<(), u32> {
    begin_path(MKDIR_BEGIN, path, 0, mode)?;
    chunks(MKDIR_PATH, path).map(|_| ())
}

/// Remove a non-directory entry or an empty directory.
#[cfg(target_arch = "dcpu32")]
pub fn remove(path: &[u8]) -> Result<(), u32> {
    path_at(REMOVE, crate::AT_FDCWD, path, 0, 0).map(|_| ())
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn rmdir(path: &[u8]) -> Result<(), u32> {
    begin_path(RMDIR_BEGIN, path, 0, 0)?;
    chunks(RMDIR_PATH, path).map(|_| ())
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn mkdirat(dirfd: i32, path: &[u8], mode: u32) -> Result<(), u32> {
    path_at(MKDIRAT, dirfd, path, mode, 0).map(|_| ())
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn mkfifo(path: &[u8], mode: u32) -> Result<(), u32> {
    mkfifoat(crate::AT_FDCWD, path, mode)
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn mkfifoat(dirfd: i32, path: &[u8], mode: u32) -> Result<(), u32> {
    path_at(MKSPECIALAT, dirfd, path, mode, 0).map(|_| ())
}

/// Create a filesystem socket node with no bound endpoint.
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn mk_socket_at(dirfd: i32, path: &[u8], mode: u32) -> Result<(), u32> {
    path_at(MKSPECIALAT, dirfd, path, mode, crate::stat::S_IFSOCK).map(|_| ())
}

/// Create a special inode using the current working directory for a relative path.
#[cfg(target_arch = "dcpu32")]
pub fn mknod(path: &[u8], mode: u32, device: u32) -> Result<(), u32> {
    mknodat(crate::AT_FDCWD, path, mode, device)
}

/// Create a FIFO or a privileged device node with the pathname rules of `mkfifoat`.
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn mknodat(dirfd: i32, path: &[u8], mode: u32, device: u32) -> Result<(), u32> {
    use crate::stat::{S_IFBLK, S_IFCHR, S_IFDIR, S_IFIFO, S_IFMT, S_IFREG};
    if mode & !(S_IFMT | 0o7777) != 0 {
        return Err(crate::EINVAL);
    }
    match mode & S_IFMT {
        S_IFIFO if device == 0 => mkfifoat(dirfd, path, mode & !S_IFMT),
        S_IFBLK | S_IFCHR => path_at(MKNOD_DEVICE_AT, dirfd, path, mode, device).map(|_| ()),
        S_IFDIR | S_IFREG => Err(crate::EPERM),
        _ => Err(crate::EINVAL),
    }
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn unlinkat(dirfd: i32, path: &[u8], flags: u32) -> Result<(), u32> {
    path_at(UNLINKAT, dirfd, path, flags, 0).map(|_| ())
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub(crate) fn path_at(op: u32, dirfd: i32, path: &[u8], first: u32, second: u32) -> Result<usize, u32> {
    check_path(path)?;
    let mut request = [0; AT_PATH_HEADER + PATH_MAX - 1];
    let len = AT_PATH_HEADER + path.len();
    request[..4].copy_from_slice(&first.to_le_bytes());
    request[4..AT_PATH_HEADER].copy_from_slice(&second.to_le_bytes());
    request[AT_PATH_HEADER..len].copy_from_slice(path);
    crate::transport::call_read_buffer(op, dirfd as u32, &request[..len])
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn rename(old: &[u8], new: &[u8]) -> Result<(), u32> {
    path_pair(RENAME, old, new, None)
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn link(old: &[u8], new: &[u8]) -> Result<(), u32> {
    path_pair(LINK, old, new, None)
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn renameat(oldfd: i32, old: &[u8], newfd: i32, new: &[u8]) -> Result<(), u32> {
    path_pair(RENAMEAT, old, new, Some([oldfd as u32, newfd as u32, 0]))
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn linkat(oldfd: i32, old: &[u8], newfd: i32, new: &[u8], flags: u32) -> Result<(), u32> {
    path_pair(LINKAT, old, new, Some([oldfd as u32, newfd as u32, flags]))
}

#[cfg(target_arch = "dcpu32")]
pub fn symlink(target: &[u8], path: &[u8]) -> Result<(), u32> {
    symlinkat(target, crate::AT_FDCWD, path)
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn symlinkat(target: &[u8], dirfd: i32, path: &[u8]) -> Result<(), u32> {
    path_pair(SYMLINKAT, target, path, Some([0, dirfd as u32, 0]))
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
fn check_path(path: &[u8]) -> Result<(), u32> {
    if path.is_empty() {
        Err(crate::ENOENT)
    } else if path.len() >= PATH_MAX {
        Err(crate::ENAMETOOLONG)
    } else {
        Ok(())
    }
}

#[cfg(target_arch = "dcpu32")]
pub fn bind_mount(source: &[u8], target: &[u8]) -> Result<(), u32> {
    path_pair(BIND_MOUNT, source, target, None)
}

#[cfg(target_arch = "dcpu32")]
pub fn pivot_root(new_root: &[u8], put_old: &[u8]) -> Result<(), u32> {
    path_pair(PIVOT_ROOT, new_root, put_old, None)
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
fn path_pair(op: u32, old: &[u8], new: &[u8], anchors: Option<[u32; 3]>) -> Result<(), u32> {
    if (op != SYMLINKAT && old.is_empty()) || new.is_empty() {
        return Err(crate::ENOENT);
    }
    if old.len() >= PATH_MAX || new.len() >= PATH_MAX {
        return Err(crate::ENAMETOOLONG);
    }
    let mut request = [0; AT_PAIR_HEADER + 2 * (PATH_MAX - 1)];
    let mut start = 0;
    if let Some(anchors) = anchors {
        for word in anchors {
            request[start..start + 4].copy_from_slice(&word.to_le_bytes());
            start += 4;
        }
    }
    let split = start + old.len();
    let len = split + new.len();
    request[start..split].copy_from_slice(old);
    request[split..len].copy_from_slice(new);
    match crate::transport::call_read_buffer(op, old.len() as u32, &request[..len])? {
        0 => Ok(()),
        _ => Err(EIO),
    }
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn chdir(path: &[u8]) -> Result<(), u32> {
    begin_path(CHDIR_BEGIN, path, 0, 0)?;
    chunks(CHDIR_PATH, path).map(|_| ())
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn fchdir(fd: i32) -> Result<(), u32> {
    call([FCHDIR, fd as u32, 0, 0]).map(|_| ())
}

/// Writes the absolute pathname with a final NUL and returns the pathname
/// bytes excluding that NUL.
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn getcwd(output: &mut [u8]) -> Result<&[u8], u32> {
    let len = unsafe { getcwd_into(output.as_mut_ptr(), output.len()) }?;
    Ok(&output[..len - 1])
}

/// Return the boot mount list as NUL-terminated absolute paths.
/// If the archive service has exited, return the mount points known to POSIX.
/// A short buffer returns `ERANGE` before any bytes are copied.
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn mount_points(output: &mut [u8]) -> Result<&[u8], u32> {
    if output.is_empty() {
        return Err(crate::EINVAL);
    }
    let size = output.len().min(crate::statvfs::MOUNT_POINTS_MAX);
    let count = unsafe { crate::transport::call_buffer(MOUNT_POINTS, 0, output.as_mut_ptr(), size) }?;
    if count > size {
        return Err(EIO);
    }
    output.get(..count)
        .filter(|bytes| bytes.starts_with(b"/\0") && bytes.last() == Some(&0))
        .ok_or(EIO)
}

/// The destination must remain writable for the duration of the call.
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub(crate) unsafe fn getcwd_into(buffer: *mut u8, len: usize) -> Result<usize, u32> {
    if len == 0 {
        return Err(crate::EINVAL);
    }
    let size = len.min(crate::CWD_MAX);
    let count = match unsafe { crate::transport::call_buffer(GETCWD, 0, buffer, size) } {
        #[cfg(target_arch = "dcpu32")]
        Err(crate::ENAMETOOLONG) | Err(crate::ERANGE) if len > size => {
            if len > isize::MAX as usize {
                return Err(crate::EINVAL);
            }
            let output = unsafe { core::slice::from_raw_parts_mut(buffer.cast(), len) };
            return crate::walk::cwd_from_parents(output);
        }
        Err(crate::ENAMETOOLONG) => return Err(crate::ERANGE),
        result => result?,
    };
    if !(2..=size).contains(&count) {
        return Err(EIO);
    }
    Ok(count)
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
fn begin_path(op: u32, path: &[u8], arg: u32, extra: u32) -> Result<(), u32> {
    if path.len() >= PATH_MAX {
        return Err(crate::ENAMETOOLONG);
    }
    call([op | ((path.len() as u32) << 16), arg, extra, 0]).map(|_| ())
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
fn stat_result(operation: u32, fd: i32) -> Result<crate::stat::Stat, u32> {
    let mut result = crate::stat::Stat::default();
    let status = unsafe {
        crate::transport::call_buffer(operation, fd, core::ptr::from_mut(&mut result).cast(),
                                      crate::stat::STAT_BYTES)
    }?;
    if status != 0 {
        return Err(EIO);
    }
    Ok(result)
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
fn chunks(op: u32, bytes: &[u8]) -> Result<u32, u32> {
    chunks_with(op, bytes, call)
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
fn call_deferred(words: Message) -> Result<u32, u32> {
    crate::posix_ipc::call_posix_deferred(1, words).map(|reply| reply[1])
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
fn chunks_with(op: u32, bytes: &[u8], send: impl Fn(Message) -> Result<u32, u32>) -> Result<u32, u32> {
    let mut result = 0;
    for (index, chunk) in bytes.chunks(INLINE).enumerate() {
        let mut data = [0; INLINE];
        data[..chunk.len()].copy_from_slice(chunk);
        result = send([
            op | ((chunk.len() as u32) << 16),
            (index * INLINE) as u32,
            u32::from_le_bytes([data[0], data[1], data[2], data[3]]),
            u32::from_le_bytes([data[4], data[5], data[6], data[7]]),
        ])?;
    }
    Ok(result)
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn execve(
    path: &[u8],
    argv: &[&[u8]],
    envp: &[&[u8]],
) -> Result<core::convert::Infallible, u32> {
    exec_with_args(argv, envp, |args| exec_encoded(path, args))
}

#[cfg(target_arch = "dcpu32")]
pub fn fexecve(
    fd: i32,
    argv: &[&[u8]],
    envp: &[&[u8]],
) -> Result<core::convert::Infallible, u32> {
    exec_with_args(argv, envp, |args| fexec_encoded(fd, args))
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
fn exec_with_args(
    argv: &[&[u8]],
    envp: &[&[u8]],
    execute: impl FnOnce(&[u8]) -> Result<core::convert::Infallible, u32>,
) -> Result<core::convert::Infallible, u32> {
    let mut args = crate::exec::Arguments::new();
    encode_arguments(&mut args, argv.iter().copied(), envp.iter().copied())?;
    execute(args.encoded())
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub(crate) fn encode_arguments<'a>(
    args: &mut crate::exec::Arguments,
    argv: impl IntoIterator<Item = &'a [u8]>,
    envp: impl IntoIterator<Item = &'a [u8]>,
) -> Result<(), u32> {
    for argument in argv {
        args.push(0, argument)?;
    }
    for variable in envp {
        args.push(1, variable)?;
    }
    Ok(())
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub(crate) fn exec_encoded(path: &[u8], args: &[u8]) -> Result<core::convert::Infallible, u32> {
    #[cfg(all(target_arch = "aarch64", target_os = "none"))]
    let mut installed = [0; PATH_MAX];
    #[cfg(all(target_arch = "aarch64", target_os = "none"))]
    let path = if let Some(name) = path.strip_prefix(b"/bin/").or_else(||path.strip_prefix(b"/usr/bin/")).filter(|n|!n.contains(&b'/')) {
        let n = name.len()+10;
        if n>installed.len(){return Err(crate::ENAMETOOLONG);}
        installed[..10].copy_from_slice(b"/data/bin/");
        installed[10..n].copy_from_slice(name);
        &installed[..n]
    } else {path};
    begin_path(EXEC_BEGIN, path, args.len() as u32, 0)?;
    chunks(EXEC_PATH, path)?;
    chunks(EXEC_ARGS, args)?;
    // On success the kernel returns to the new entry point. A normal success
    // reply to this frame would violate the exec protocol.
    Err(EIO)
}

#[cfg(target_arch = "dcpu32")]
pub(crate) fn fexec_encoded(fd: i32, args: &[u8]) -> Result<core::convert::Infallible, u32> {
    use dcpu32_os_abi::{CALL_READ_VECTOR, IO_BUFFER_MAX};

    if args.len() <= IO_BUFFER_MAX {
        crate::transport::call_read_buffer(FEXECVE, fd as u32, args)?;
    } else {
        let span = [args.as_ptr() as u32, args.len() as u32];
        crate::transport::call_vector(CALL_READ_VECTOR, FEXECVE, fd, span.as_ptr() as u32, 1)?;
    }
    Err(EIO)
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn lseek(fd: i32, offset: i64, whence: u32) -> Result<i64, u32> {
    let mode = match whence {
        crate::SEEK_SET | crate::SEEK_CUR | crate::SEEK_END => whence,
        crate::SEEK_DATA => FILE_POSITION_DATA,
        crate::SEEK_HOLE => FILE_POSITION_HOLE,
        _ => return Err(crate::EINVAL),
    };
    seek_position(fd, offset as u64, mode).map(|position| position as i64)
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub(crate) fn directory_position(fd: i32, position: Option<u64>) -> Result<u64, u32> {
    match position {
        Some(position) => seek_position(fd, position, DIR_POSITION_SET),
        None => seek_position(fd, 0, DIR_POSITION_GET),
    }
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
fn seek_position(fd: i32, position: u64, whence: u32) -> Result<u64, u32> {
    let [_, lo, hi, _] = call_words([
        LSEEK | (whence << 16),
        fd as u32,
        position as u32,
        (position >> 32) as u32,
    ])?;
    Ok(u64::from(lo) | (u64::from(hi) << 32))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{server::Server, EBADF};

    #[test]
    fn writes_binary_across_messages_and_validates_empty_fd() {
        let input = b"\0\x80\xffabcdefghijk";
        let mut output = [0; 14];
        let mut offset = 0;
        let mut server = Server::new();
        let mut call = |message| {
            let [errno, count, ..] = server.dispatch(
                1,
                message,
                |b| {
                    output[offset] = b;
                    offset += 1;
                },
                |_| panic!(),
            );
            if errno == 0 {
                Ok(count)
            } else {
                Err(errno)
            }
        };
        assert_eq!(write_with(2, input, 0, &mut call), Ok(input.len()));
        assert_eq!(write_with(-1, &[], 0, &mut call), Err(EBADF));
        assert_eq!(write_with(1, &[], 0, call), Ok(0));
        assert_eq!(&output, input);
    }

    #[test]
    fn partial_success_survives_peer_failure() {
        let mut calls = 0;
        let result = write_with(1, &[1; INLINE + 1], 0, |_| {
            calls += 1;
            if calls == 1 {
                Ok(INLINE as u32)
            } else {
                Err(EIO)
            }
        });
        assert_eq!(result, Ok(INLINE));
        assert_eq!(write_with(1, &[1; 3], 0, |_| Ok(1)), Ok(1));
        assert_eq!(write_with(1, &[], 0, |_| Ok(1)), Err(EIO));
    }
}
