//! Byte-oriented C stream state over a seekable or streaming descriptor.
use core::mem::MaybeUninit;

use crate::{EIO, EOVERFLOW, ESPIPE, SEEK_CUR, SEEK_END, SEEK_SET};
use crate::protocol::IO_CANCELED;

pub(crate) trait Descriptor {
    fn read(&mut self, bytes: &mut [MaybeUninit<u8>]) -> Result<usize, u32>;
    fn write(&mut self, bytes: &[u8]) -> Result<usize, u32>;
    fn seek(&mut self, offset: i64, whence: u32) -> Result<i64, u32>;
    fn size(&mut self) -> Result<i64, u32>;
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Direction {
    Idle,
    Reading,
    Writing,
}

pub(crate) struct Stream {
    direction: Direction,
    start: usize,
    end: usize,
    pushback: [u8; 4],
    pushed: usize,
    pub(crate) eof: bool,
    pub(crate) error: bool,
}

type Transfer = Result<usize, (usize, u32)>;

impl Stream {
    pub(crate) const fn new() -> Self {
        Self { direction: Direction::Idle, start: 0, end: 0, pushback: [0; 4], pushed: 0, eof: false, error: false }
    }

    fn unread(&self) -> i64 {
        if self.direction == Direction::Reading {
            (self.end - self.start + self.pushed) as i64
        } else {
            0
        }
    }

    fn reset_buffer(&mut self) {
        self.start = 0;
        self.end = 0;
        self.pushed = 0;
        self.direction = Direction::Idle;
    }

    pub(crate) fn push_back(&mut self, byte: u8) -> bool {
        self.push_back_bytes(&[byte])
    }

    pub(crate) fn push_back_bytes(&mut self, bytes: &[u8]) -> bool {
        self.pushed == 0 && self.restore_read(bytes)
    }

    pub(crate) fn restore_read(&mut self, bytes: &[u8]) -> bool {
        if self.direction == Direction::Writing || bytes.len() > self.pushback.len() - self.pushed {
            return false;
        }
        self.direction = Direction::Reading;
        for (slot, &byte) in self.pushback[self.pushed..].iter_mut().zip(bytes.iter().rev()) {
            *slot = byte;
        }
        self.pushed += bytes.len();
        self.eof = false;
        true
    }

    fn drain(&mut self, io: &mut impl Descriptor, buffer: &mut [u8]) -> Result<(), u32> {
        let mut sent = 0;
        while sent < self.end {
            match io.write(&buffer[sent..self.end]) {
                Ok(count) if count != 0 => sent += count,
                result => {
                    // A later fflush can retry the suffix after a short write.
                    buffer.copy_within(sent..self.end, 0);
                    self.end -= sent;
                    let error = result.err().unwrap_or(EIO);
                    self.error |= error != IO_CANCELED;
                    return Err(error);
                }
            }
        }
        self.end = 0;
        Ok(())
    }

    pub(crate) fn flush_output(&mut self, io: &mut impl Descriptor, buffer: &mut [u8]) -> Result<(), u32> {
        if self.direction == Direction::Writing {
            self.drain(io, buffer)?;
        }
        Ok(())
    }

    pub(crate) fn flush(&mut self, io: &mut impl Descriptor, buffer: &mut [u8]) -> Result<(), u32> {
        self.flush_output(io, buffer)?;
        if self.direction == Direction::Writing {
            self.reset_buffer();
        }
        let unread = self.unread();
        if unread != 0 {
            match io.seek(-unread, SEEK_CUR) {
                Ok(_) => self.reset_buffer(),
                // Non-seekable input retains its pending bytes.
                Err(ESPIPE) => (),
                Err(error) => {
                    self.error = true;
                    return Err(error);
                }
            }
        }
        Ok(())
    }

    pub(crate) fn position(&self, io: &mut impl Descriptor, append: bool) -> Result<i64, u32> {
        let offset = io.seek(0, SEEK_CUR)?;
        if self.direction == Direction::Writing && self.end != 0 {
            let base = if append { io.size()? } else { offset };
            return base.checked_add(self.end as i64).ok_or(EOVERFLOW);
        }
        offset.checked_sub(self.unread()).ok_or(EOVERFLOW)
    }

    pub(crate) fn seek(
        &mut self, io: &mut impl Descriptor, buffer: &mut [u8], offset: i64, whence: u32,
    ) -> Result<(), u32> {
        if !matches!(whence, SEEK_SET | SEEK_CUR | SEEK_END) {
            return Err(crate::EINVAL);
        }
        self.flush_output(io, buffer)?;
        let delta = if whence == SEEK_CUR { self.unread() } else { 0 };
        io.seek(offset.checked_sub(delta).ok_or(EOVERFLOW)?, whence)?;
        self.reset_buffer();
        self.eof = false;
        Ok(())
    }

    pub(crate) fn read(
        &mut self, io: &mut impl Descriptor, buffer: &mut [u8], output: &mut [MaybeUninit<u8>],
    ) -> Transfer {
        self.read_until(io, buffer, output, None)
    }

    pub(crate) fn read_until(
        &mut self, io: &mut impl Descriptor, buffer: &mut [u8], output: &mut [MaybeUninit<u8>],
        delimiter: Option<u8>,
    ) -> Transfer {
        if output.is_empty() || self.eof {
            return Ok(0);
        }
        self.flush_output(io, buffer).map_err(|error| (0, error))?;
        self.direction = Direction::Reading;
        let mut done = 0;
        while self.pushed != 0 && done < output.len() {
            self.pushed -= 1;
            let byte = self.pushback[self.pushed];
            output[done].write(byte);
            done += 1;
            if delimiter == Some(byte) {
                return Ok(done);
            }
        }
        while done < output.len() {
            let available = self.end - self.start;
            if available != 0 {
                let limit = available.min(output.len() - done);
                let bytes = &buffer[self.start..self.start + limit];
                let end = delimiter.and_then(|value| bytes.iter().position(|&byte| byte == value));
                let count = end.map_or(limit, |at| at + 1);
                for (to, &from) in output[done..done + count].iter_mut().zip(&bytes[..count]) {
                    to.write(from);
                }
                self.start += count;
                done += count;
                if end.is_some() {
                    return Ok(done);
                }
                continue;
            }
            self.start = 0;
            self.end = 0;
            let direct = buffer.is_empty() || (delimiter.is_none() && output.len() - done >= buffer.len());
            let target = if direct {
                if delimiter.is_some() { &mut output[done..done + 1] } else { &mut output[done..] }
            } else {
                // u8 and MaybeUninit<u8> have the same layout and all bytes
                // exposed from this buffer were initialized by the descriptor.
                unsafe { core::slice::from_raw_parts_mut(buffer.as_mut_ptr().cast(), buffer.len()) }
            };
            match io.read(target) {
                Ok(0) => {
                    self.eof = true;
                    break;
                }
                Ok(count) if direct => {
                    done += count;
                    if delimiter.is_some() && delimiter == Some(unsafe { output[done - 1].assume_init() }) {
                        return Ok(done);
                    }
                }
                Ok(count) => self.end = count,
                Err(error) => {
                    self.error |= error != IO_CANCELED;
                    return Err((done, error));
                }
            }
        }
        Ok(done)
    }

    pub(crate) fn write(
        &mut self, io: &mut impl Descriptor, buffer: &mut [u8], input: &[u8], line: bool,
    ) -> Transfer {
        if input.is_empty() {
            return Ok(0);
        }
        if self.direction != Direction::Writing {
            let unread = self.unread();
            if unread != 0 {
                io.seek(-unread, SEEK_CUR).map_err(|error| {
                    self.error = true;
                    (0, error)
                })?;
            }
            self.reset_buffer();
            self.direction = Direction::Writing;
        }
        let mut done = 0;
        while done < input.len() {
            if buffer.is_empty() || (!line && self.end == 0 && input.len() - done >= buffer.len()) {
                match io.write(&input[done..]) {
                    Ok(count) if count != 0 => done += count,
                    result => {
                        let error = result.err().unwrap_or(EIO);
                        self.error |= error != IO_CANCELED;
                        return Err((done, error));
                    }
                }
                continue;
            }
            let free = buffer.len() - self.end;
            let part = &input[done..done + free.min(input.len() - done)];
            let newline = if line { part.iter().position(|&byte| byte == b'\n') } else { None };
            let count = newline.map_or(part.len(), |index| index + 1);
            buffer[self.end..self.end + count].copy_from_slice(&part[..count]);
            self.end += count;
            done += count;
            if self.end == buffer.len() || newline.is_some() {
                if let Err(error) = self.drain(io, buffer) {
                    // Keep older output queued so the caller can resubmit
                    // the unreported suffix from just this transfer.
                    let unsent = self.end.min(count);
                    self.end -= unsent;
                    return Err((done - unsent, error));
                }
            }
        }
        Ok(done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EAGAIN;

    struct Device {
        bytes: [u8; 16],
        position: usize,
        length: usize,
        write_limit: usize,
        seekable: bool,
    }

    impl Device {
        fn new() -> Self {
            Self { bytes: [0; 16], position: 0, length: 0, write_limit: 16, seekable: true }
        }
    }

    impl Descriptor for Device {
        fn read(&mut self, bytes: &mut [MaybeUninit<u8>]) -> Result<usize, u32> {
            let count = bytes.len().min(self.length.saturating_sub(self.position));
            for (byte, &value) in bytes.iter_mut().zip(&self.bytes[self.position..self.position + count]) {
                byte.write(value);
            }
            self.position += count;
            Ok(count)
        }

        fn write(&mut self, bytes: &[u8]) -> Result<usize, u32> {
            let count = bytes.len().min(self.write_limit.saturating_sub(self.position));
            if count == 0 {
                return Err(EAGAIN);
            }
            self.bytes[self.position..self.position + count].copy_from_slice(&bytes[..count]);
            self.position += count;
            self.length = self.length.max(self.position);
            Ok(count)
        }

        fn seek(&mut self, offset: i64, whence: u32) -> Result<i64, u32> {
            if !self.seekable {
                return Err(ESPIPE);
            }
            let base = match whence {
                SEEK_SET => 0,
                SEEK_CUR => self.position,
                _ => self.length,
            };
            self.position = usize::try_from(base as i64 + offset).map_err(|_| crate::EINVAL)?;
            Ok(self.position as i64)
        }

        fn size(&mut self) -> Result<i64, u32> {
            Ok(self.length as i64)
        }
    }

    #[test]
    fn failed_flush_retries_exactly_the_unwritten_suffix() {
        let mut stream = Stream::new();
        let mut io = Device::new();
        let mut buffer = [0; 8];
        assert_eq!(stream.write(&mut io, &mut buffer, b"abcdef", false), Ok(6));
        assert_eq!(stream.position(&mut io, true), Ok(6));
        io.write_limit = 2;
        assert_eq!(stream.flush(&mut io, &mut buffer), Err(EAGAIN));
        assert!(stream.error);
        assert_eq!(&io.bytes[..2], b"ab");
        // A failed line write reports only bytes written and keeps earlier
        // buffered bytes so a retry cannot duplicate the failed newline.
        assert_eq!(stream.write(&mut io, &mut buffer, b"\n", true), Err((0, EAGAIN)));
        io.write_limit = 16;
        assert_eq!(stream.flush_output(&mut io, &mut buffer), Ok(()));
        assert_eq!(stream.write(&mut io, &mut buffer, b"\n", true), Ok(1));
        assert_eq!(&io.bytes[..io.length], b"abcdef\n");
    }

    #[test]
    fn unread_buffer_and_pushback_determine_the_seek_position() {
        let mut stream = Stream::new();
        let mut io = Device::new();
        let mut buffer = [0; 8];
        io.bytes[..5].copy_from_slice(b"abcde");
        io.length = 5;
        let mut byte = [MaybeUninit::uninit()];
        assert_eq!(stream.read(&mut io, &mut buffer, &mut byte), Ok(1));
        assert_eq!(io.position, 5);
        assert!(stream.push_back(b'x'));
        assert_eq!(stream.position(&mut io, false), Ok(0));
        assert_eq!(stream.seek(&mut io, &mut buffer, 1, SEEK_CUR), Ok(()));
        assert_eq!(stream.read(&mut io, &mut buffer, &mut byte), Ok(1));
        assert_eq!(unsafe { byte[0].assume_init() }, b'b');
        assert_eq!(stream.flush(&mut io, &mut buffer), Ok(()));
        assert_eq!(io.position, 2);
        io.seekable = false;
        assert_eq!(stream.read(&mut io, &mut buffer, &mut byte), Ok(1));
        assert_eq!(stream.flush(&mut io, &mut buffer), Ok(()));
        assert_eq!(stream.read(&mut io, &mut buffer, &mut byte), Ok(1));
        assert_eq!(unsafe { byte[0].assume_init() }, b'd');
    }
}
