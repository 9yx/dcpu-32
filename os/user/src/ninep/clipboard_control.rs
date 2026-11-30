use crate::{clipboard::Clipboard, EBADF, EBUSY, EINVAL, ENOENT, EOVERFLOW, EPERM};

use crate::clipboard::ClipboardOwner;

pub const CLIPBOARD_PATH: &[u8] = b"/dev/userclipboard";
pub const CLIPBOARD_INFO_PATH: &[u8] = b"/dev/userclipinfo";
pub const CLIPBOARD_INFO_BYTES: usize = 12;

#[repr(u8)]
pub enum ClipboardCommand {
    Open = 1,
    Empty = 2,
    Set = 3,
    Get = 4,
    Next = 5,
}

enum Reply {
    None,
    Number(u32),
    Data(u32),
}

struct OpenClipboard {
    process: Option<u32>,
    window: Option<u32>,
    offset: u64,
    reply_start: u64,
    reply: Reply,
    dirty: bool,
}

pub(super) struct ClipboardControl<'a> {
    clipboard: Clipboard<'a>,
    opened: Option<OpenClipboard>,
}

impl<'a> ClipboardControl<'a> {
    pub(super) fn new(committed: &'a mut [u8], staging: &'a mut [u8]) -> Self {
        Self { clipboard: Clipboard::new(committed, staging), opened: None }
    }

    pub(super) fn open(&mut self, process: u32) -> Result<(), u32> {
        if process == 0 {
            return Err(EPERM);
        }
        if self.opened.is_some() {
            return Err(EBUSY);
        }
        self.opened = Some(OpenClipboard {
            process: Some(process),
            window: None,
            offset: 0,
            reply_start: 0,
            reply: Reply::None,
            dirty: false,
        });
        Ok(())
    }

    pub(super) fn close(&mut self) -> bool {
        let dirty = self.opened.take().is_some_and(|state| state.dirty);
        self.clipboard.cancel_upload();
        dirty
    }

    pub(super) fn owner_window(&self) -> u32 {
        self.clipboard.owner().map_or(0, |owner| owner.window)
    }

    pub(super) fn reset_process(&mut self, process: u32) {
        self.clipboard.reset_process(process);
        if let Some(state) = self.opened.as_mut().filter(|state| state.process == Some(process)) {
            state.process = None;
        }
    }

    pub(super) fn window_destroyed(&mut self, window: u32) {
        self.clipboard.window_destroyed(window);
        if let Some(state) = self.opened.as_mut().filter(|state| state.window == Some(window)) {
            state.window = Some(0);
        }
    }

    pub(super) fn write(&mut self, offset: u64, input: &[u8], owns: impl FnOnce(u32, u32) -> bool) -> Result<usize, u32> {
        let state = self.opened.as_mut().ok_or(EBADF)?;
        if state.offset != offset {
            return Err(EINVAL);
        }
        let end = offset.checked_add(input.len() as u64).ok_or(EOVERFLOW)?;
        let reply = if self.clipboard.uploading() {
            self.clipboard.upload(input)?;
            state.dirty |= !self.clipboard.uploading();
            Reply::None
        } else if let Some(window) = state.window {
            let opener = state.process.filter(|_| window != 0).map(|process| ClipboardOwner { process, window });
            let reply = Self::request(&mut self.clipboard, opener, input)?;
            let verb = input[0];
            if verb == ClipboardCommand::Empty as u8 || verb == ClipboardCommand::Set as u8 {
                state.dirty |= !self.clipboard.uploading();
            }
            reply
        } else {
            let (verb, payload) = input.split_first().ok_or(EINVAL)?;
            if *verb != ClipboardCommand::Open as u8 || payload.len() != 4 {
                return Err(EINVAL);
            }
            let window = word(payload);
            if window != 0 && !state.process.is_some_and(|process| owns(process, window)) {
                return Err(ENOENT);
            }
            state.window = Some(window);
            Reply::None
        };
        state.offset = end;
        state.reply_start = end;
        state.reply = reply;
        Ok(input.len())
    }

    fn request(clipboard: &mut Clipboard<'_>, opener: Option<ClipboardOwner>, input: &[u8]) -> Result<Reply, u32> {
        let (&verb, payload) = input.split_first().ok_or(EINVAL)?;
        match (verb, payload.len()) {
            (verb, 0) if verb == ClipboardCommand::Empty as u8 => clipboard.empty(opener),
            (verb, 8) if verb == ClipboardCommand::Set as u8 => {
                clipboard.begin(word(&payload[..4]), word(&payload[4..]) as usize)?;
            }
            (verb, 4) if verb == ClipboardCommand::Get as u8 => {
                let format = word(payload);
                clipboard.data(format)?;
                return Ok(Reply::Data(format));
            }
            (verb, 4) if verb == ClipboardCommand::Next as u8 => {
                return Ok(Reply::Number(clipboard.next_format(word(payload))));
            }
            _ => return Err(EINVAL),
        }
        Ok(Reply::None)
    }

    pub(super) fn read(&mut self, offset: u64, output: &mut [u8]) -> Result<usize, u32> {
        let state = self.opened.as_mut().ok_or(EBADF)?;
        if state.offset != offset || state.window.is_none() {
            return Err(EINVAL);
        }
        let position = usize::try_from(offset - state.reply_start).map_err(|_| EOVERFLOW)?;
        let count = match state.reply {
            Reply::None => 0,
            Reply::Number(value) => copy_at(&value.to_le_bytes(), position, output),
            Reply::Data(format) => {
                let data = self.clipboard.data(format)?;
                let header = (data.len() as u32).to_le_bytes();
                let head = copy_at(&header, position, output);
                head + copy_at(data, position.saturating_sub(header.len()), &mut output[head..])
            }
        };
        state.offset = offset.checked_add(count as u64).ok_or(EOVERFLOW)?;
        Ok(count)
    }

    pub(super) fn read_info(&self, offset: u64, output: &mut [u8]) -> Result<usize, u32> {
        if offset != 0 {
            return Ok(0);
        }
        let record = output.get_mut(..CLIPBOARD_INFO_BYTES).ok_or(EINVAL)?;
        let (process, window) = self.clipboard.owner().map_or((0, 0), |owner| (owner.process, owner.window));
        record[..4].copy_from_slice(&process.to_le_bytes());
        record[4..8].copy_from_slice(&window.to_le_bytes());
        record[8..].copy_from_slice(&self.clipboard.count().to_le_bytes());
        Ok(record.len())
    }
}

fn word(bytes: &[u8]) -> u32 {
    u32::from_le_bytes(bytes.try_into().unwrap())
}

fn copy_at(input: &[u8], offset: usize, output: &mut [u8]) -> usize {
    let tail = input.get(offset..).unwrap_or_default();
    let count = tail.len().min(output.len());
    output[..count].copy_from_slice(&tail[..count]);
    count
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ENOSPC;

    fn write(export: &mut ClipboardControl<'_>, offset: u64, input: &[u8]) -> Result<usize, u32> {
        export.write(offset, input, |process, window| matches!((process, window), (7, 0x1002a) | (8, 15)))
    }

    #[test]
    fn clipboard_stream_commits_by_format_and_preserves_data_on_clunk() {
        let mut bytes = [0; 8];
        let mut scratch = [0; 8];
        let mut export = ClipboardControl::new(&mut bytes, &mut scratch);
        let mut info = [0; CLIPBOARD_INFO_BYTES];
        assert_eq!(export.read_info(0, &mut info), Ok(12));
        assert_eq!(info, [0; 12]);
        assert_eq!(export.open(0), Err(EPERM));
        export.open(7).unwrap();
        assert_eq!(export.open(8), Err(EBUSY));
        assert_eq!(write(&mut export, 0, &[2]), Err(EINVAL));
        assert_eq!(write(&mut export, 0, &[1, 8, 0, 0, 0, 42, 0, 1, 0]), Err(EINVAL));
        assert_eq!(write(&mut export, 0, &[1, 42, 0, 1, 0]), Ok(5));
        assert_eq!(write(&mut export, 5, &[2]), Ok(1));
        assert_eq!(write(&mut export, 6, &[3, 2, 0, 0, 0, 6, 0, 0, 0]), Ok(9));
        assert_eq!(write(&mut export, 15, b"a"), Ok(1));
        assert_eq!(write(&mut export, 16, b"bcdef"), Ok(5));
        assert_eq!(write(&mut export, 21, &[3, 1, 0, 0, 0, 3, 0, 0, 0]), Err(ENOSPC));
        assert_eq!(write(&mut export, 21, &[3, 1, 0, 0, 0, 2, 0, 0, 0]), Ok(9));
        assert_eq!(write(&mut export, 30, b"XY"), Ok(2));
        assert_eq!(write(&mut export, 32, &[3, 2, 0, 0, 0, 2, 0, 0, 0]), Ok(9));
        assert_eq!(write(&mut export, 41, b"AB"), Ok(2));
        assert_eq!(write(&mut export, 43, &[3, 1, 0, 0, 0, 6, 0, 0, 0]), Ok(9));
        assert_eq!(write(&mut export, 52, b"zzz"), Ok(3));
        assert_eq!(write(&mut export, 55, b"toolong"), Err(EINVAL));
        export.close();

        assert_eq!(export.read_info(0, &mut info), Ok(12));
        assert_eq!(info, [7, 0, 0, 0, 42, 0, 1, 0, 2, 0, 0, 0]);
        export.reset_process(7);
        assert_eq!(export.read_info(0, &mut info), Ok(12));
        assert_eq!(info, [0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0]);
        export.open(8).unwrap();
        assert_eq!(write(&mut export, 0, &[1, 15, 0, 0, 0]), Ok(5));
        assert_eq!(write(&mut export, 5, &[5, 0, 0, 0, 0]), Ok(5));
        let mut reply = [0; 6];
        assert_eq!(export.read(10, &mut reply[..4]), Ok(4));
        assert_eq!(word(&reply[..4]), 2);
        assert_eq!(write(&mut export, 14, &[5, 2, 0, 0, 0]), Ok(5));
        assert_eq!(export.read(19, &mut reply[..4]), Ok(4));
        assert_eq!(word(&reply[..4]), 1);
        assert_eq!(write(&mut export, 23, &[4, 2, 0, 0, 0]), Ok(5));
        assert_eq!(export.read(28, &mut reply), Ok(6));
        assert_eq!(&reply, b"\x02\0\0\0AB");
        assert_eq!(write(&mut export, 34, &[4, 1, 0, 0, 0]), Ok(5));
        assert_eq!(export.read(39, &mut reply[..2]), Ok(2));
        assert_eq!(export.read(41, &mut reply[2..]), Ok(4));
        assert_eq!(&reply, b"\x02\0\0\0XY");
        export.reset_process(8);
        assert_eq!(write(&mut export, 45, &[2]), Ok(1));
        assert_eq!(write(&mut export, 46, &[4, 1, 0, 0, 0]), Err(ENOENT));
        assert_eq!(export.read_info(0, &mut info), Ok(12));
        assert_eq!(info, [0; 12]);
    }
}
