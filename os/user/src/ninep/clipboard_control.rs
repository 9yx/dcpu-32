use crate::{clipboard::Clipboard, EAGAIN, EBADF, EBUSY, EINVAL, EMFILE, ENOENT, EOVERFLOW, EPERM};

use crate::clipboard::{ClipboardOwner, CF_OWNERDISPLAY};

pub const CLIPBOARD_PATH: &[u8] = b"/dev/userclipboard";
pub const CLIPBOARD_NATIVE_PATH: &[u8] = b"/dev/userclipopen";
pub const CLIPBOARD_INFO_PATH: &[u8] = b"/dev/userclipinfo";
pub const CLIPBOARD_INFO_BYTES: usize = 12;
pub const CLIPBOARD_EMPTY_BYTES: usize = 5;
pub const CLIPBOARD_EMPTY_START: u8 = 1;
pub const CLIPBOARD_EMPTY_FINISH: u8 = 2;
pub const CLIPBOARD_RENDER_BYTES: usize = 9;
pub const CLIPBOARD_RENDER_REQUEST: u8 = 1;

#[repr(u8)]
pub enum ClipboardCommand {
    Open = 1,
    Empty = 2,
    Set = 3,
    Get = 4,
    Next = 5,
    OpenNative = 6,
    Defer = 7,
    Render = 8,
}

#[derive(Clone, Copy)]
enum Reply {
    None,
    Number(u32),
    Data(u32),
}

struct OpenClipboard {
    lease: u32,
    process: Option<u32>,
    window: Option<u32>,
    native: bool,
    dirty: bool,
    empty_call: Option<u8>,
    render: Option<Render>,
    upload_stream: Option<u8>,
}

#[derive(Clone, Copy)]
struct Render {
    call: u8,
    owner: ClipboardOwner,
    format: u32,
}

impl OpenClipboard {
    fn opener(&self) -> Option<ClipboardOwner> {
        let window = self.window.filter(|&window| window != 0)?;
        Some(ClipboardOwner { process: self.process?, window })
    }
}

#[derive(Clone, Copy)]
struct Stream {
    process: Option<u32>,
    lease: Option<u32>,
    offset: u64,
    reply_start: u64,
    reply: Reply,
    rendering: bool,
}

pub(super) struct ClipboardControl<'a> {
    clipboard: Clipboard<'a>,
    opened: Option<OpenClipboard>,
    streams: [Option<Stream>; 16],
    next_lease: u32,
}

impl<'a> ClipboardControl<'a> {
    pub(super) const fn new(committed: &'a mut [u8], staging: &'a mut [u8]) -> Self {
        Self { clipboard: Clipboard::new(committed, staging), opened: None, streams: [None; 16], next_lease: 1 }
    }

    pub(super) fn open(&mut self, process: u32, native: bool) -> Result<u8, u32> {
        if process == 0 {
            return Err(EPERM);
        }
        if !native && self.opened.is_some() {
            return Err(EBUSY);
        }
        let index = self.streams.iter().position(Option::is_none).ok_or(EMFILE)?;
        let lease = if native { None } else { Some(self.acquire(process, None, false)?) };
        self.streams[index] = Some(Stream {
            process: Some(process), lease, offset: 0, reply_start: 0, reply: Reply::None, rendering: false,
        });
        Ok(index as u8)
    }

    fn acquire(&mut self, process: u32, window: Option<u32>, native: bool) -> Result<u32, u32> {
        let lease = self.next_lease;
        self.next_lease = lease.checked_add(1).ok_or(EOVERFLOW)?;
        self.opened = Some(OpenClipboard {
            lease,
            process: Some(process),
            window,
            native,
            dirty: false,
            empty_call: None,
            render: None,
            upload_stream: None,
        });
        Ok(lease)
    }

    pub(super) fn close(&mut self, slot: u8) -> Option<(u32, bool, Option<u8>)> {
        let stream = self.streams[usize::from(slot)].take()?;
        if stream.rendering {
            if let Some(state) = self.opened.as_mut().filter(|state| state.upload_stream == Some(slot)) {
                state.upload_stream = None;
                self.clipboard.cancel_upload();
            }
            return None;
        }
        let lease = stream.lease?;
        if self.opened.as_ref()?.lease != lease {
            return None;
        }
        let state = self.opened.take()?;
        self.clipboard.cancel_upload();
        let call = state.empty_call.or_else(|| state.render.map(|render| render.call));
        Some((state.lease, state.dirty, call))
    }

    pub(super) fn check_lease(&self, process: u32, lease: u32) -> Result<(), u32> {
        let state = self.opened.as_ref().filter(|state| state.lease == lease).ok_or(EBADF)?;
        if state.process == Some(process) && state.window.is_some() { Ok(()) } else { Err(EPERM) }
    }

    pub(super) fn open_lease(&self) -> Option<u32> {
        self.opened.as_ref().map(|state| state.lease)
    }

    pub(super) fn owner_window(&self) -> u32 {
        self.clipboard.owner().map_or(0, |owner| owner.window)
    }

    pub(super) fn owner_display(&self) -> Option<ClipboardOwner> {
        self.clipboard.owner_display()
    }

    pub(super) fn begin_empty(
        &mut self, process: u32, lease: u32, slot: u8,
        notify: impl FnOnce(Option<ClipboardOwner>) -> Result<(), u32>,
    ) -> Result<(), u32> {
        self.check_lease(process, lease)?;
        let state = self.opened.as_mut().unwrap();
        if state.empty_call.is_some() || state.render.is_some() || self.clipboard.uploading() {
            return Err(EBUSY);
        }
        notify(self.clipboard.owner())?;
        state.empty_call = Some(slot);
        Ok(())
    }

    pub(super) fn finish_empty(&mut self, process: u32, lease: u32, slot: u8) -> Result<(), u32> {
        self.check_lease(process, lease)?;
        let state = self.opened.as_mut().unwrap();
        if state.empty_call != Some(slot) {
            return Err(EINVAL);
        }
        self.clipboard.empty(state.opener());
        state.empty_call = None;
        state.dirty = true;
        for stream in self.streams.iter_mut().flatten() {
            if stream.lease == Some(lease) && matches!(stream.reply, Reply::Data(_)) {
                stream.reply = Reply::None;
                stream.reply_start = stream.offset;
            }
        }
        Ok(())
    }

    pub(super) fn cancel_call(&mut self, slot: u8) {
        if let Some(state) = self.opened.as_mut().filter(|state| state.empty_call == Some(slot)) {
            state.empty_call = None;
        }
        self.cancel_render(|render| render.call == slot);
    }

    pub(super) fn begin_render(
        &mut self, process: u32, lease: u32, slot: u8, format: u32,
        notify: impl FnOnce(Option<ClipboardOwner>) -> Result<(), u32>,
    ) -> Result<(), u32> {
        self.check_lease(process, lease)?;
        let state = self.opened.as_mut().unwrap();
        if state.empty_call.is_some() || state.render.is_some() || self.clipboard.uploading() {
            return Err(EBUSY);
        }
        match self.clipboard.data(format) {
            Ok(_) if format != CF_OWNERDISPLAY => return notify(None),
            Ok(_) | Err(EAGAIN) => (),
            Err(errno) => return Err(errno),
        }
        let owner = self.clipboard.owner().ok_or(ENOENT)?;
        notify(Some(owner))?;
        state.render = Some(Render { call: slot, owner, format });
        Ok(())
    }

    fn cancel_render(&mut self, matches: impl FnOnce(Render) -> bool) {
        if let Some(state) = self.opened.as_mut().filter(|state| state.render.is_some_and(matches)) {
            state.render = None;
            state.upload_stream = None;
            self.clipboard.cancel_upload();
        }
    }

    pub(super) fn reset_process(&mut self, process: u32) -> bool {
        let is_opener = self.opened.as_ref().is_some_and(|state| state.process == Some(process));
        self.cancel_render(|render| is_opener || render.owner.process == process);
        let released = self.clipboard.reset_process(process);
        for stream in self.streams.iter_mut().flatten().filter(|stream| stream.process == Some(process)) {
            stream.process = None;
        }
        if let Some(state) = self.opened.as_mut().filter(|state| state.process == Some(process)) {
            state.process = None;
            state.empty_call = None;
        }
        self.owner_released(released)
    }

    pub(super) fn window_destroyed(&mut self, window: u32) -> bool {
        self.cancel_render(|render| render.owner.window == window);
        let released = self.clipboard.window_destroyed(window);
        if let Some(state) = self.opened.as_mut().filter(|state| state.window == Some(window)) {
            state.window = Some(0);
        }
        self.owner_released(released)
    }

    fn owner_released(&mut self, discarded: Option<bool>) -> bool {
        let Some(discarded) = discarded else { return false };
        let dirty = self.opened.as_mut().is_some_and(|state| core::mem::take(&mut state.dirty));
        discarded || dirty
    }

    pub(super) fn write(
        &mut self, slot: u8, offset: u64, input: &[u8], owns: impl FnOnce(u32, u32) -> bool,
    ) -> Result<usize, u32> {
        let index = usize::from(slot);
        let mut stream = self.streams[index].ok_or(EBADF)?;
        if stream.offset != offset {
            return Err(EINVAL);
        }
        let end = offset.checked_add(input.len() as u64).ok_or(EOVERFLOW)?;
        let reply = if stream.rendering {
            let state = self.opened.as_mut().filter(|state| state.upload_stream == Some(slot)).ok_or(EBADF)?;
            Self::upload(&mut self.clipboard, state, input)?;
            Reply::None
        } else if let Some(lease) = stream.lease {
            let state = self.opened.as_mut().filter(|state| state.lease == lease).ok_or(EBADF)?;
            Self::write_open(&mut self.clipboard, state, slot, input, owns)?
        } else if input.first() == Some(&(ClipboardCommand::Render as u8)) {
            self.start_render_upload(slot, stream.process.ok_or(EPERM)?, &input[1..])?;
            stream.rendering = true;
            Reply::None
        } else {
            let process = stream.process.ok_or(EPERM)?;
            let (window, native) = Self::open_window(input, Some(process), owns)?;
            if !native {
                return Err(EINVAL);
            }
            let lease = self.acquire_native(process, window)?;
            stream.lease = Some(lease);
            Reply::Number(lease)
        };
        stream.offset = end;
        stream.reply_start = end;
        stream.reply = reply;
        self.streams[index] = Some(stream);
        Ok(input.len())
    }

    fn acquire_native(&mut self, process: u32, window: u32) -> Result<u32, u32> {
        let Some(state) = &self.opened else {
            return self.acquire(process, Some(window), true);
        };
        if state.native && state.process == Some(process) && state.window == Some(window) {
            return Ok(state.lease);
        }
        if state.native && state.process.is_some() && state.window == Some(0) && window == 0
            && state.empty_call.is_none() && state.render.is_none()
        {
            let dirty = state.dirty;
            let lease = self.acquire(process, Some(0), true)?;
            self.clipboard.cancel_upload();
            self.opened.as_mut().unwrap().dirty = dirty;
            return Ok(lease);
        }
        // The native client yields once for contention with a different process.
        if state.process.is_some_and(|opener| opener != process) {
            return Err(EAGAIN);
        }
        Err(EBUSY)
    }

    fn start_render_upload(&mut self, slot: u8, process: u32, payload: &[u8]) -> Result<(), u32> {
        if payload.len() != 12 {
            return Err(EINVAL);
        }
        let owner = ClipboardOwner { process, window: word(&payload[..4]) };
        let format = word(&payload[4..8]);
        let state = self.opened.as_mut().ok_or(EPERM)?;
        if !state.render.is_some_and(|render| render.owner == owner && render.format == format) {
            return Err(EPERM);
        }
        let owner_display = format == CF_OWNERDISPLAY && self.clipboard.owner_display() == Some(owner);
        if (!owner_display && self.clipboard.data(format) != Err(EAGAIN)) || state.upload_stream.is_some() {
            return Err(EBUSY);
        }
        self.clipboard.begin(format, word(&payload[8..]) as usize)?;
        if self.clipboard.uploading() {
            state.upload_stream = Some(slot);
        } else {
            state.dirty = true;
        }
        Ok(())
    }

    fn upload(clipboard: &mut Clipboard<'_>, state: &mut OpenClipboard, input: &[u8]) -> Result<(), u32> {
        clipboard.upload(input)?;
        if !clipboard.uploading() {
            state.upload_stream = None;
            state.dirty = true;
        }
        Ok(())
    }

    fn write_open(
        clipboard: &mut Clipboard<'_>, state: &mut OpenClipboard, slot: u8, input: &[u8],
        owns: impl FnOnce(u32, u32) -> bool,
    ) -> Result<Reply, u32> {
        if state.empty_call.is_some() || state.render.is_some() || state.upload_stream.is_some_and(|upload| upload != slot) {
            return Err(EBUSY);
        }
        if state.upload_stream.is_some() {
            Self::upload(clipboard, state, input)?;
            return Ok(Reply::None);
        }
        if state.window.is_none() {
            let (window, native) = Self::open_window(input, state.process, owns)?;
            state.window = Some(window);
            return Ok(if native { Reply::Number(state.lease) } else { Reply::None });
        }
        let reply = Self::request(clipboard, state.opener(), input)?;
        let verb = input[0];
        if clipboard.uploading() {
            state.upload_stream = Some(slot);
        } else if [ClipboardCommand::Empty as u8, ClipboardCommand::Set as u8, ClipboardCommand::Defer as u8].contains(&verb) {
            state.dirty = true;
        }
        Ok(reply)
    }

    fn open_window(input: &[u8], process: Option<u32>, owns: impl FnOnce(u32, u32) -> bool) -> Result<(u32, bool), u32> {
        let (&verb, payload) = input.split_first().ok_or(EINVAL)?;
        let native = verb == ClipboardCommand::OpenNative as u8;
        if (!native && verb != ClipboardCommand::Open as u8) || payload.len() != 4 {
            return Err(EINVAL);
        }
        let window = word(payload);
        if window != 0 && !process.is_some_and(|process| owns(process, window)) {
            return Err(ENOENT);
        }
        Ok((window, native))
    }

    fn request(clipboard: &mut Clipboard<'_>, opener: Option<ClipboardOwner>, input: &[u8]) -> Result<Reply, u32> {
        let (&verb, payload) = input.split_first().ok_or(EINVAL)?;
        match (verb, payload.len()) {
            (verb, 0) if verb == ClipboardCommand::Empty as u8 => clipboard.empty(opener),
            (verb, 8) if verb == ClipboardCommand::Set as u8 => {
                let format = word(&payload[..4]);
                if format == CF_OWNERDISPLAY && (opener.is_none() || clipboard.owner() != opener) {
                    return Err(EPERM);
                }
                clipboard.begin(format, word(&payload[4..]) as usize)?;
            }
            (verb, 4) if verb == ClipboardCommand::Defer as u8 => {
                if opener.is_none() || clipboard.owner() != opener {
                    return Err(EPERM);
                }
                clipboard.defer(word(payload))?;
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

    pub(super) fn read(&mut self, slot: u8, offset: u64, output: &mut [u8]) -> Result<usize, u32> {
        let stream = self.streams[usize::from(slot)].as_mut().ok_or(EBADF)?;
        let state = self.opened.as_ref().filter(|state| Some(state.lease) == stream.lease).ok_or(EBADF)?;
        if stream.offset != offset || state.window.is_none() {
            return Err(EINVAL);
        }
        let position = usize::try_from(offset - stream.reply_start).map_err(|_| EOVERFLOW)?;
        let count = match stream.reply {
            Reply::None => 0,
            Reply::Number(value) => copy_at(&value.to_le_bytes(), position, output),
            Reply::Data(format) => {
                let data = self.clipboard.data(format)?;
                let header = (data.len() as u32).to_le_bytes();
                let head = copy_at(&header, position, output);
                head + copy_at(data, position.saturating_sub(header.len()), &mut output[head..])
            }
        };
        stream.offset = offset.checked_add(count as u64).ok_or(EOVERFLOW)?;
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
        export.write(0, offset, input, |process, window| matches!((process, window), (7, 0x1002a) | (8, 15)))
    }

    #[test]
    fn native_streams_share_one_lease_and_keep_uploads_on_their_originating_stream() {
        let mut bytes = [0; 8];
        let mut scratch = [0; 8];
        let mut export = ClipboardControl::new(&mut bytes, &mut scratch);
        let native_open = [ClipboardCommand::OpenNative as u8, 0, 0, 0, 0];
        let first = export.open(7, true).unwrap();
        let alias = export.open(7, true).unwrap();
        let foreign = export.open(8, true).unwrap();
        assert_eq!(export.write(first, 0, &native_open, |_, _| false), Ok(5));
        assert_eq!(export.write(alias, 0, &native_open, |_, _| false), Ok(5));
        let foreign_window = [ClipboardCommand::OpenNative as u8, 15, 0, 0, 0];
        assert_eq!(export.write(foreign, 0, &foreign_window, |process, window| (process, window) == (8, 15)), Err(EAGAIN));
        let mut lease = [0; 4];
        let mut repeated = [0; 4];
        assert_eq!(export.read(first, 5, &mut lease), Ok(4));
        assert_eq!(export.read(alias, 5, &mut repeated), Ok(4));
        assert_eq!(lease, repeated);

        assert_eq!(export.write(first, 9, &[3, 1, 0, 0, 0, 2, 0, 0, 0], |_, _| false), Ok(9));
        assert_eq!(export.write(alias, 9, b"XX", |_, _| false), Err(EBUSY));
        assert_eq!(export.write(first, 18, b"AB", |_, _| false), Ok(2));
        assert_eq!(export.close(alias), Some((word(&lease), true, None)));
        assert_eq!(export.write(first, 20, &[2], |_, _| false), Err(EBADF));

        assert_eq!(export.write(foreign, 0, &native_open, |_, _| false), Ok(5));
        assert_eq!(export.read(foreign, 5, &mut repeated), Ok(4));
        assert_ne!(lease, repeated);
        assert_eq!(export.close(first), None);
        assert_eq!(export.check_lease(8, word(&repeated)), Ok(()));
    }

    #[test]
    fn native_null_open_transfers_the_lease_and_keeps_only_committed_formats() {
        let mut bytes = [0; 8];
        let mut scratch = [0; 8];
        let mut export = ClipboardControl::new(&mut bytes, &mut scratch);
        let open = [ClipboardCommand::OpenNative as u8, 0, 0, 0, 0];
        let first = export.open(7, true).unwrap();
        let next = export.open(8, true).unwrap();
        let stranger = export.open(9, true).unwrap();
        let owns = |_, _| false;
        assert_eq!(export.write(first, 0, &open, owns), Ok(5));
        let mut reply = [0; 6];
        assert_eq!(export.read(first, 5, &mut reply), Ok(4));
        let old = word(&reply[..4]);
        export.begin_empty(7, old, 0, |_| Ok(())).unwrap();
        assert_eq!(export.write(next, 0, &open, owns), Err(EAGAIN));
        export.finish_empty(7, old, 0).unwrap();
        assert_eq!(export.write(first, 9, &[3, 1, 0, 0, 0, 2, 0, 0, 0], owns), Ok(9));
        assert_eq!(export.write(first, 18, b"AB", owns), Ok(2));
        assert_eq!(export.write(first, 20, &[3, 2, 0, 0, 0, 2, 0, 0, 0], owns), Ok(9));
        assert_eq!(export.write(first, 29, b"X", owns), Ok(1));
        assert_eq!(export.write(stranger, 0, &[6, 42, 0, 0, 0], owns), Err(ENOENT));
        assert_eq!(export.check_lease(7, old), Ok(()));

        assert_eq!(export.write(next, 0, &open, owns), Ok(5));
        assert_eq!(export.read(next, 5, &mut reply), Ok(4));
        let new = word(&reply[..4]);
        assert_ne!(old, new);
        assert_eq!(export.check_lease(7, old), Err(EBADF));
        assert_eq!(export.check_lease(7, new), Err(EPERM));
        assert_eq!(export.read(first, 30, &mut reply), Err(EBADF));
        assert_eq!(export.write(first, 30, b"Y", owns), Err(EBADF));
        assert_eq!(export.close(first), None);
        assert_eq!(export.write(next, 9, &[4, 2, 0, 0, 0], owns), Err(ENOENT));
        assert_eq!(export.write(next, 9, &[4, 1, 0, 0, 0], owns), Ok(5));
        assert_eq!(export.read(next, 14, &mut reply), Ok(6));
        assert_eq!(reply, *b"\x02\0\0\0AB");
        assert_eq!(export.close(next), Some((new, true, None)));
    }

    #[test]
    fn clipboard_stream_commits_by_format_and_preserves_data_on_clunk() {
        let mut bytes = [0; 8];
        let mut scratch = [0; 8];
        let mut export = ClipboardControl::new(&mut bytes, &mut scratch);
        let mut info = [0; CLIPBOARD_INFO_BYTES];
        assert_eq!(export.read_info(0, &mut info), Ok(12));
        assert_eq!(info, [0; 12]);
        assert_eq!(export.open(0, false), Err(EPERM));
        assert_eq!(export.open(7, false), Ok(0));
        assert_eq!(export.open(8, false), Err(EBUSY));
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
        export.close(0);

        assert_eq!(export.read_info(0, &mut info), Ok(12));
        assert_eq!(info, [7, 0, 0, 0, 42, 0, 1, 0, 2, 0, 0, 0]);
        export.reset_process(7);
        assert_eq!(export.read_info(0, &mut info), Ok(12));
        assert_eq!(info, [0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0]);
        assert_eq!(export.open(8, false), Ok(0));
        assert_eq!(write(&mut export, 0, &[1, 15, 0, 0, 0]), Ok(5));
        assert_eq!(write(&mut export, 5, &[5, 0, 0, 0, 0]), Ok(5));
        let mut reply = [0; 6];
        assert_eq!(export.read(0, 10, &mut reply[..4]), Ok(4));
        assert_eq!(word(&reply[..4]), 2);
        assert_eq!(write(&mut export, 14, &[5, 2, 0, 0, 0]), Ok(5));
        assert_eq!(export.read(0, 19, &mut reply[..4]), Ok(4));
        assert_eq!(word(&reply[..4]), 1);
        assert_eq!(write(&mut export, 23, &[4, 2, 0, 0, 0]), Ok(5));
        assert_eq!(export.read(0, 28, &mut reply), Ok(6));
        assert_eq!(&reply, b"\x02\0\0\0AB");
        assert_eq!(write(&mut export, 34, &[4, 1, 0, 0, 0]), Ok(5));
        assert_eq!(export.read(0, 39, &mut reply[..2]), Ok(2));
        assert_eq!(export.read(0, 41, &mut reply[2..]), Ok(4));
        assert_eq!(&reply, b"\x02\0\0\0XY");
        export.reset_process(8);
        assert_eq!(write(&mut export, 45, &[2]), Ok(1));
        assert_eq!(write(&mut export, 46, &[4, 1, 0, 0, 0]), Err(ENOENT));
        assert_eq!(export.read_info(0, &mut info), Ok(12));
        assert_eq!(info, [0; 12]);
    }
}
