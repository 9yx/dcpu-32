//! Compose console log records and send them through the POSIX service.
use core::fmt::{self, Write};

use crate::{
    calendar::CivilTime, format::Output, protocol::{LOG_RECORD_MAX, SYSLOG_WRITE}, EINVAL, EIO,
};

pub(crate) const TAG_MAX: usize = 63;

/// Send one message with a syslog facility and severity packed into `priority`.
/// Concatenate the supplied byte slices, escape control bytes and fit the result
/// to the console record limit. The current process ID is optional.
pub fn write<'a>(
    priority: u16, tag: &[u8], with_pid: bool, parts: impl IntoIterator<Item = &'a [u8]>,
) -> Result<(), u32> {
    if priority > 0x03ff {
        return Err(EINVAL);
    }
    let pid = with_pid.then(crate::getpid).transpose()?;
    let mut record = Record::new(priority, tag, pid);
    for part in parts {
        record.append(part);
    }
    record.send()
}

pub(crate) struct Record {
    bytes: [u8; LOG_RECORD_MAX],
    length: usize,
    truncated: bool,
}

impl Record {
    pub(crate) fn new(priority: u16, tag: &[u8], pid: Option<u32>) -> Self {
        let mut record = Self { bytes: [0; LOG_RECORD_MAX], length: 0, truncated: false };
        let time =
            CivilTime::from_epoch(crate::time::clock_gettime(crate::time::CLOCK_REALTIME).map_or(0, |ts| ts.tv_sec));
        let _ = write!(
            &mut record,
            "<{}>{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z ",
            priority, time.year, time.month, time.day, time.hour, time.minute, time.second,
        );
        record.append(&tag[..tag.len().min(TAG_MAX)]);
        if let Some(pid) = pid {
            let _ = write!(&mut record, "[{pid}]");
        }
        record.append(b": ");
        record
    }

    pub(crate) fn send(mut self) -> Result<(), u32> {
        self.bytes[self.length] = b'\n';
        let bytes = &self.bytes[..=self.length];
        let count = crate::transport::call_read_buffer(SYSLOG_WRITE, 0, bytes)?;
        if count == bytes.len() { Ok(()) } else { Err(EIO) }
    }

    pub(crate) fn append(&mut self, data: &[u8]) {
        if self.truncated {
            return;
        }
        const HEX: &[u8; 16] = b"0123456789abcdef";
        for &byte in data {
            let escape = [
                b'\\',
                b'x',
                HEX[(byte >> 4) as usize],
                HEX[(byte & 15) as usize],
            ];
            let data = if (b' '..=b'~').contains(&byte) {
                core::slice::from_ref(&byte)
            } else {
                &escape
            };
            if self.length + data.len() >= self.bytes.len() {
                // Leave room for the line ending and never split an escape.
                self.truncated = true;
                break;
            }
            self.bytes[self.length..self.length + data.len()].copy_from_slice(data);
            self.length += data.len();
        }
    }
}

impl fmt::Write for Record {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        self.append(text.as_bytes());
        Ok(())
    }
}

impl Output for Record {
    type Error = u32;

    fn bytes(&mut self, data: &[u8]) -> Result<(), u32> {
        self.append(data);
        Ok(())
    }

    fn repeat(&mut self, byte: u8, count: usize) -> Result<(), u32> {
        let count = count.min(LOG_RECORD_MAX - 1 - self.length);
        for _ in 0..count {
            self.append(core::slice::from_ref(&byte));
        }
        Ok(())
    }
}
