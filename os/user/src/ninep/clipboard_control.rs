use crate::{clipboard::Clipboard, EAGAIN, EBADF, EBUSY, EINVAL, EMFILE, ENOENT, EOVERFLOW, EPERM};

use crate::clipboard::{pm_only, pm_storage_format, ClipboardOwner, CF_OWNERDISPLAY};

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
    OpenPm = 9,
    ClosePm = 10,
    PmFormatInfo = 11,
    SetPm = 12,
    UploadPm = 13,
    CancelPm = 14,
    GetPm = 15,
    RenderPm = 16,
}

#[derive(Clone, Copy)]
enum Reply {
    None,
    Number(u32),
    PmQuery(u32),
    Data(u32),
}

struct OpenClipboard {
    lease: u32,
    process: Option<u32>,
    window: Option<u32>,
    native: bool,
    pm_thread: Option<u32>,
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
    waiting_pm: Option<u32>,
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
            process: Some(process), lease, offset: 0, reply_start: 0, reply: Reply::None,
            rendering: false, waiting_pm: None,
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
            pm_thread: None,
            dirty: false,
            empty_call: None,
            render: None,
            upload_stream: None,
        });
        Ok(lease)
    }

    pub(super) fn close(&mut self, slot: u8) -> Option<(u32, bool, Option<u8>)> {
        let stream = self.streams[usize::from(slot)].take()?;
        self.release(slot, stream)
    }

    fn release(&mut self, slot: u8, stream: Stream) -> Option<(u32, bool, Option<u8>)> {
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

    pub(super) fn close_pm(&mut self, slot: u8, offset: u64) -> Result<Option<(u32, bool, Option<u8>)>, u32> {
        let stream = self.streams[usize::from(slot)].as_mut().ok_or(EBADF)?;
        if stream.offset != offset { return Err(EINVAL); }
        let end = offset.checked_add(1).ok_or(EOVERFLOW)?;
        let state = *stream;
        stream.lease = None;
        stream.waiting_pm = None;
        stream.reply = Reply::None;
        stream.offset = end;
        stream.reply_start = end;
        Ok(self.release(slot, state))
    }

    pub(super) fn write_pm(&mut self, slot: u8, offset: u64, input: &[u8]) -> Result<usize, u32> {
        let index = usize::from(slot);
        let stream = self.streams[index].as_mut().ok_or(EBADF)?;
        if stream.offset != offset { return Err(EINVAL); }
        let (&verb, body) = input.split_first().ok_or(EINVAL)?;
        if matches!(verb, v if v == ClipboardCommand::PmFormatInfo as u8 || v == ClipboardCommand::Next as u8) {
            if body.len() != 4 || stream.process.is_none() || stream.waiting_pm.is_some() {
                return Err(EINVAL);
            }
            let format = u16::try_from(word(body)).map_err(|_| EINVAL)?;
            let value = if verb == ClipboardCommand::PmFormatInfo as u8 {
                self.clipboard.pm_format_info(format).map_or(u32::MAX, u32::from)
            } else {
                u32::from(self.clipboard.next_pm_format(format))
            };
            stream.offset = offset.checked_add(input.len() as u64).ok_or(EOVERFLOW)?;
            stream.reply_start = stream.offset;
            stream.reply = Reply::PmQuery(value);
            return Ok(input.len());
        }
        if verb == ClipboardCommand::RenderPm as u8 && body.len() == 12 {
            let process = stream.process.ok_or(EBADF)?;
            if stream.lease.is_some() || stream.rendering || stream.waiting_pm.is_some() {
                return Err(EINVAL);
            }
            let window = word(&body[..4]);
            let format = u16::from_le_bytes(body[4..6].try_into().unwrap());
            let flags = u16::from_le_bytes(body[6..8].try_into().unwrap());
            let len = word(&body[8..]) as usize;
            let end = offset.checked_add(input.len() as u64).ok_or(EOVERFLOW)?;
            let state = Self::check_render_upload(
                self.opened.as_mut(), &self.clipboard, ClipboardOwner { process, window }, pm_storage_format(format),
            )?;
            self.clipboard.begin_pm(format, flags, Some(len))?;
            Self::track_upload(&self.clipboard, state, slot);
            stream.rendering = true;
            stream.offset = end;
            stream.reply_start = end;
            stream.reply = Reply::None;
            return Ok(input.len());
        }
        if verb != ClipboardCommand::OpenPm as u8 {
            let process = stream.process.ok_or(EBADF)?;
            let state = self.opened.as_mut().filter(|state| {
                if stream.rendering {
                    state.upload_stream == Some(slot)
                        && state.render.is_some_and(|render| render.owner.process == process)
                } else {
                    stream.lease == Some(state.lease) && state.process == Some(process) && state.pm_thread.is_some()
                }
            }).ok_or(EBADF)?;
            let end = offset.checked_add(input.len() as u64).ok_or(EOVERFLOW)?;
            let reply = if !stream.rendering && verb == ClipboardCommand::GetPm as u8 && body.len() == 2 {
                let format = u16::from_le_bytes(body.try_into().unwrap());
                Reply::Data(self.clipboard.pm_data_format(format)?)
            } else if stream.rendering {
                if verb != ClipboardCommand::UploadPm as u8 { return Err(EINVAL); }
                Self::upload(&mut self.clipboard, state, body)?;
                Reply::None
            } else {
                Self::write_pm_data(&mut self.clipboard, state, slot, verb, body)?;
                Reply::None
            };
            stream.offset = end;
            stream.reply_start = end;
            stream.reply = reply;
            return Ok(input.len());
        }
        if body.len() != 4
            || stream.lease.is_some() || stream.waiting_pm.is_some() || stream.process.is_none()
        {
            return Err(EINVAL);
        }
        let thread = word(body);
        if thread == 0 { return Err(EINVAL); }
        stream.offset = offset.checked_add(input.len() as u64).ok_or(EOVERFLOW)?;
        stream.reply_start = stream.offset;
        stream.waiting_pm = Some(thread);
        Ok(input.len())
    }

    fn write_pm_data(
        clipboard: &mut Clipboard<'_>, state: &mut OpenClipboard, slot: u8, verb: u8, body: &[u8],
    ) -> Result<(), u32> {
        if state.empty_call.is_some() || state.render.is_some() {
            return Err(EBUSY);
        }
        match verb {
            verb if verb == ClipboardCommand::SetPm as u8 && body.len() == 8 => {
                if state.upload_stream.is_some() { return Err(EBUSY); }
                let format = u16::from_le_bytes(body[..2].try_into().unwrap());
                let flags = u16::from_le_bytes(body[2..4].try_into().unwrap());
                let size = word(&body[4..]);
                clipboard.begin_pm(format, flags, (size != u32::MAX).then_some(size as usize))?;
                Self::track_upload(clipboard, state, slot);
            }
            verb if verb == ClipboardCommand::UploadPm as u8 && state.upload_stream == Some(slot) =>
                Self::upload(clipboard, state, body)?,
            verb if verb == ClipboardCommand::CancelPm as u8 && body.is_empty() && state.upload_stream == Some(slot) => {
                clipboard.cancel_upload();
                state.upload_stream = None;
            }
            _ => return Err(EINVAL),
        }
        Ok(())
    }

    pub(super) fn pm_ready(&self, slot: u8) -> Result<i64, u32> {
        let stream = self.streams[usize::from(slot)].ok_or(EBADF)?;
        let process = stream.process.ok_or(EBADF)?;
        if let Some(thread) = stream.waiting_pm {
            let ready = self.opened.as_ref().is_none_or(|state| {
                state.process == Some(process) && state.pm_thread == Some(thread)
            });
            return Ok(i64::from(ready) * 4);
        }
        let ready = matches!(stream.reply, Reply::PmQuery(_))
            || self.open_lease() == stream.lease && stream.lease.is_some() && matches!(stream.reply, Reply::Number(_));
        Ok(if ready { 4u64.saturating_sub(stream.offset - stream.reply_start) as i64 } else { 0 })
    }

    pub(super) fn check_lease(&self, process: u32, lease: u32) -> Result<(), u32> {
        let state = self.opened.as_ref().filter(|state| state.lease == lease).ok_or(EBADF)?;
        if state.process == Some(process) && state.window.is_some() { Ok(()) } else { Err(EPERM) }
    }

    pub(super) fn open_lease(&self) -> Option<u32> {
        self.opened.as_ref().map(|state| state.lease)
    }

    pub(super) fn pm_thread(&self, process: u32, lease: u32) -> Result<u32, u32> {
        self.check_lease(process, lease)?;
        self.opened.as_ref().and_then(|state| state.pm_thread).ok_or(EPERM)
    }

    pub(super) fn owner(&self) -> Option<ClipboardOwner> {
        self.clipboard.owner()
    }

    pub(super) fn set_pm_owner(&mut self, owner: Option<ClipboardOwner>) -> Result<(), u32> {
        let busy = self.opened.as_ref().is_some_and(|state| {
            state.empty_call.is_some() || state.render.is_some() || state.upload_stream.is_some()
        });
        if busy { return Err(EBUSY); }
        self.clipboard.set_owner(owner);
        Ok(())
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
        let mut dirty = false;
        if let Some(state) = self.opened.as_mut().filter(|state| state.process == Some(process)) {
            if state.pm_thread.is_some() {
                dirty = state.dirty;
                self.opened = None;
                self.clipboard.cancel_upload();
            } else {
                state.process = None;
                state.empty_call = None;
            }
        }
        self.owner_released(released) || dirty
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
        let state = Self::check_render_upload(self.opened.as_mut(), &self.clipboard, owner, format)?;
        self.clipboard.begin(format, word(&payload[8..]) as usize)?;
        Self::track_upload(&self.clipboard, state, slot);
        Ok(())
    }

    fn check_render_upload<'state>(
        state: Option<&'state mut OpenClipboard>, clipboard: &Clipboard<'_>, owner: ClipboardOwner, format: u32,
    ) -> Result<&'state mut OpenClipboard, u32> {
        let state = state.ok_or(EPERM)?;
        if !state.render.is_some_and(|render| render.owner == owner && render.format == format) {
            return Err(EPERM);
        }
        let owner_display = format == CF_OWNERDISPLAY && clipboard.owner_display() == Some(owner);
        if (!owner_display && clipboard.data(format) != Err(EAGAIN)) || state.upload_stream.is_some() {
            return Err(EBUSY);
        }
        Ok(state)
    }

    fn track_upload(clipboard: &Clipboard<'_>, state: &mut OpenClipboard, slot: u8) {
        if clipboard.uploading() {
            state.upload_stream = Some(slot);
        } else {
            state.dirty = true;
        }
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
                if pm_only(format) { return Err(ENOENT); }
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
        let index = usize::from(slot);
        let pending = self.streams[index].ok_or(EBADF)?;
        if let Some(thread) = pending.waiting_pm {
            if pending.offset != offset || output.len() < 4 { return Err(EINVAL); }
            let process = pending.process.ok_or(EBADF)?;
            let lease = match &self.opened {
                None => {
                    let lease = self.acquire(process, Some(0), false)?;
                    self.opened.as_mut().unwrap().pm_thread = Some(thread);
                    lease
                }
                Some(state) if state.process == Some(process) && state.pm_thread == Some(thread) => state.lease,
                Some(_) => return Err(EAGAIN),
            };
            let stream = self.streams[index].as_mut().unwrap();
            stream.waiting_pm = None;
            stream.lease = Some(lease);
            stream.reply = Reply::Number(lease);
        }
        let stream = self.streams[index].as_mut().unwrap();
        if stream.offset != offset { return Err(EINVAL); }
        if matches!(stream.reply, Reply::PmQuery(_)) {
            stream.process.ok_or(EBADF)?;
        } else {
            let state = self.opened.as_ref().filter(|state| Some(state.lease) == stream.lease).ok_or(EBADF)?;
            if state.window.is_none() { return Err(EINVAL); }
        }
        let position = usize::try_from(offset - stream.reply_start).map_err(|_| EOVERFLOW)?;
        let count = match stream.reply {
            Reply::None => 0,
            Reply::Number(value) | Reply::PmQuery(value) => copy_at(&value.to_le_bytes(), position, output),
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

#[cfg(test)]
mod pm_tests {
    use super::*;

    #[test]
    fn pm_upload_requires_a_lease_and_commits_payload_bytes_after_the_last_chunk() {
        let mut contents = [0; 32];
        let mut staging = [0; 32];
        let mut control = ClipboardControl::new(&mut contents, &mut staging);
        let writer = control.open(10, true).unwrap();
        let observer = control.open(11, true).unwrap();
        let header = [ClipboardCommand::SetPm as u8, 3, 0, 1, 4, 3, 0, 0, 0];
        let upload = ClipboardCommand::UploadPm as u8;
        let cancel = ClipboardCommand::CancelPm as u8;
        assert_eq!(control.write_pm(writer, 0, &header), Err(EBADF));
        assert_eq!(control.write_pm(writer, 0, &[ClipboardCommand::OpenPm as u8, 4, 0, 0, 0]), Ok(5));
        assert_eq!(control.read(writer, 5, &mut [0; 4]), Ok(4));
        assert_eq!(control.write_pm(writer, 9, &header), Ok(9));
        assert_eq!(control.write_pm(observer, 0, &[upload, b'x']), Err(EBADF));
        assert_eq!(control.write_pm(writer, 18, &[upload, b'x', b'y']), Ok(3));
        assert_eq!(control.clipboard.data(0x81), Err(ENOENT));
        assert_eq!(control.write_pm(writer, 21, &[cancel]), Ok(1));
        assert_eq!(control.write_pm(writer, 22, &header), Ok(9));
        assert_eq!(control.write_pm(writer, 31, &[upload, b'x', b'y']), Ok(3));
        assert_eq!(control.write_pm(writer, 34, &[upload, ClipboardCommand::ClosePm as u8]), Ok(2));
        assert_eq!(control.clipboard.data(0x81), Ok(&b"xy\n"[..]));
        assert_eq!(control.clipboard.pm_format_info(3), Some(0x0401));
        let get = [ClipboardCommand::GetPm as u8, 3, 0];
        let mut result = [0; 7];
        assert_eq!(control.write_pm(observer, 0, &get), Err(EBADF));
        assert_eq!(control.write_pm(writer, 36, &get), Ok(3));
        assert_eq!(control.read(writer, 39, &mut result), Ok(7));
        assert_eq!(&result, b"\x03\0\0\0xy\n");
        assert!(control.close_pm(writer, 46).unwrap().unwrap().1);
    }

    #[test]
    fn only_the_requested_pm_owner_can_supply_deferred_data() {
        let mut contents = [0; 32];
        let mut staging = [0; 32];
        let mut control = ClipboardControl::new(&mut contents, &mut staging);
        let owner = ClipboardOwner { process: 10, window: 4 };
        control.clipboard.set_owner(Some(owner));
        control.clipboard.begin_pm(3, 0x0400, None).unwrap();
        let opener = control.open(11, true).unwrap();
        let render = control.open(10, true).unwrap();
        let wrong = control.open(12, true).unwrap();
        assert_eq!(control.write_pm(opener, 0, &[ClipboardCommand::OpenPm as u8, 7, 0, 0, 0]), Ok(5));
        let mut lease = [0; 4];
        assert_eq!(control.read(opener, 5, &mut lease), Ok(4));
        let lease = u32::from_le_bytes(lease);
        let get = [ClipboardCommand::GetPm as u8, 3, 0];
        let produce = [ClipboardCommand::RenderPm as u8, 4, 0, 0, 0, 3, 0, 0, 4, 3, 0, 0, 0];
        assert_eq!(control.write_pm(opener, 9, &get), Err(EAGAIN));
        assert_eq!(control.write_pm(render, 0, &produce), Err(EPERM));
        control.begin_render(11, lease, 7, 0x81, |target| {
            assert_eq!(target, Some(owner));
            Ok(())
        }).unwrap();
        assert_eq!(control.write_pm(wrong, 0, &produce), Err(EPERM));
        assert_eq!(control.write_pm(render, 0, &produce), Ok(13));
        assert_eq!(control.write_pm(render, 13, &[ClipboardCommand::UploadPm as u8, b'o', b'k', 0]), Ok(4));
        assert_eq!(control.close(render), None);
        control.cancel_call(7);
        assert_eq!(control.write_pm(opener, 9, &get), Ok(3));
        let mut result = [0; 7];
        assert_eq!(control.read(opener, 12, &mut result), Ok(7));
        assert_eq!(&result, b"\x03\0\0\0ok\0");
    }

    #[test]
    fn pm_clipboard_waits_for_exclusive_access_and_enumerates_shared_formats() {
        let mut contents = [0; 256];
        let mut staging = [0; 256];
        let mut control = ClipboardControl::new(&mut contents, &mut staging);
        control.clipboard.begin(1, 4).unwrap();
        control.clipboard.upload(b"abc\0").unwrap();
        control.clipboard.begin(13, 1).unwrap();
        control.clipboard.upload(b"x").unwrap();

        let first = control.open(10, true).unwrap();
        let other_thread = control.open(10, true).unwrap();
        let other_process = control.open(11, true).unwrap();
        let mut lease = [0; 4];
        let open = |thread| [ClipboardCommand::OpenPm as u8, thread, 0, 0, 0];
        assert_eq!(control.write_pm(first, 0, &open(4)), Ok(5));
        assert_eq!(control.pm_ready(first), Ok(4));
        assert_eq!(control.read(first, 5, &mut lease), Ok(4));
        let first_lease = u32::from_le_bytes(lease);
        assert_eq!(control.write_pm(other_thread, 0, &open(5)), Ok(5));
        assert_eq!(control.write_pm(other_process, 0, &open(4)), Ok(5));
        assert_eq!(control.pm_ready(other_thread), Ok(0));
        assert_eq!(control.pm_ready(other_process), Ok(0));
        assert_eq!(control.read(other_process, 5, &mut lease), Err(EAGAIN));
        assert_eq!(control.write_pm(first, 9, &[ClipboardCommand::Next as u8, 0, 0, 0, 0]), Ok(5));
        assert_eq!(control.read(first, 14, &mut lease), Ok(4));
        assert_eq!(u32::from_le_bytes(lease), 1);

        assert_eq!(control.close_pm(first, 18), Ok(Some((first_lease, false, None))));
        assert_eq!(control.pm_ready(other_process), Ok(4));
        assert_eq!(control.read(other_process, 5, &mut lease), Ok(4));
        let second_lease = u32::from_le_bytes(lease);
        assert_ne!(second_lease, first_lease);
        assert_eq!(control.close(first), None);
        assert_eq!(control.pm_ready(other_thread), Ok(0));
        assert_eq!(control.write_pm(other_process, 9, &[ClipboardCommand::Next as u8, 1, 0, 0, 0]), Ok(5));
        assert_eq!(control.read(other_process, 14, &mut lease), Ok(4));
        assert_eq!(u32::from_le_bytes(lease), 13);
        assert!(!control.reset_process(11));
        assert_eq!(control.pm_ready(other_thread), Ok(4));
    }
}
