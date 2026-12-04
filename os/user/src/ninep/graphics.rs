//! The framebuffer export, independent of MMIO and kernel transport.

use super::{
    clipboard_control::{
        ClipboardControl, CLIPBOARD_EMPTY_BYTES, CLIPBOARD_EMPTY_FINISH, CLIPBOARD_EMPTY_START,
        CLIPBOARD_RENDER_BYTES, CLIPBOARD_RENDER_REQUEST,
    },
    devices::DeviceNode, font_session::FontSession, message_control::MessageControl,
    viewer_control::{chain_change, ViewerControl},
    DirectoryEntry, Qid, StandardDevices, Tree,
};
use crate::{
    clipboard::{ClipboardOwner, WM_CHANGECBCHAIN, WM_DESTROYCLIPBOARD, WM_DRAWCLIPBOARD, WM_RENDERFORMAT},
    dirent::DT_CHR,
    session_calls::{
        CallResult, SessionCalls, USER_CALL_BYTES, USER_REPLY_BYTES, USER_RESULT_BYTES, USER_SEND_RDEV,
        USER_VIEWER_REMOVE_BYTES, USER_VIEWER_SEND_BYTES, USER_WINDOW_RELEASE, USER_WINDOW_RELEASE_BYTES,
    },
    session_messages::{SessionMessage, SessionMessages, POSTED_USER_MESSAGE_BYTES, USER_EVENT_RDEV, USER_MESSAGE_BYTES},
    session_windows::SessionWindows,
    stat::{Stat, S_IFCHR},
    EACCES, EBADF, EBUSY, EINVAL, ENOENT, ENOTDIR, EOVERFLOW, EPERM, O_RDONLY, O_RDWR, O_WRONLY,
};

pub const HGC_WIDTH: usize = 720;
pub const HGC_HEIGHT: usize = 348;
pub const HGC_STRIDE: usize = HGC_WIDTH / 8;
pub const HGC_FRAME_BYTES: usize = HGC_STRIDE * HGC_HEIGHT;
pub const LPT1_PATH: &[u8] = b"/dev/lpt1";
pub const USER_WINDOW_PATH: &[u8] = b"/dev/userwindow";
pub const USER_EVENT_PATH: &[u8] = b"/dev/userevent";
const WM_USER: u32 = 0x0400;

#[derive(Clone, Copy)]
#[repr(u8)]
pub enum HgcControl {
    Blank = 0,
    Unblank = 1,
    Text = 2,
    Graphics = 3,
}

/// A complete, row-major 1-bit framebuffer becomes visible on present.
pub trait FrameSink {
    fn stage(&mut self, offset: usize, bytes: &[u8]);
    fn present(&mut self);
    fn set_output_enabled(&mut self, enabled: bool);
    fn graphics_mode(&self) -> bool;
    fn set_graphics_mode(&mut self, graphics: bool);
}

pub struct GraphicsExport<'a, D> {
    standard: StandardDevices,
    display: D,
    // The single writer owns this stream offset until its fid is clunked.
    writer: Option<u64>,
    fonts: Option<FontSession<'a>>,
    messages: Option<MessageControl<'a>>,
    clipboard: Option<ClipboardControl<'a>>,
    viewers: ViewerControl,
    windows: SessionWindows,
    events: SessionMessages,
    calls: SessionCalls,
    message_clock: fn() -> Result<u32, u32>,
    parallel: Option<ParallelPort>,
}

struct ParallelPort {
    send: fn(&[u8]) -> Result<usize, u32>,
    open: bool,
}

impl<'a, D: FrameSink> GraphicsExport<'a, D> {
    pub const fn new(display: D, message_clock: fn() -> Result<u32, u32>) -> Self {
        Self {
            standard: StandardDevices::EMPTY,
            display,
            writer: None,
            fonts: None,
            messages: None,
            clipboard: None,
            viewers: ViewerControl::new(),
            windows: SessionWindows::new(),
            events: SessionMessages::new(),
            calls: SessionCalls::new(),
            message_clock,
            parallel: None,
        }
    }

    pub const fn with_entropy(mut self, source: super::EntropySource) -> Self {
        self.standard = StandardDevices::with_entropy(source);
        self
    }

    pub const fn with_terminal_clock(
        mut self, clock: fn() -> Result<crate::stat::Timespec, u32>,
    ) -> Self {
        self.standard = self.standard.with_clock(clock);
        self
    }

    pub const fn with_ptys(mut self, ptys: &'static mut super::PtyExport) -> Self {
        self.standard = self.standard.with_ptys(ptys);
        self
    }

    pub fn with_fonts(mut self, storage: &'a mut [u8]) -> Self {
        self.fonts = Some(FontSession::new(storage));
        self
    }

    pub fn with_registered_messages(mut self, storage: &'a mut [u8]) -> Self {
        self.messages = Some(MessageControl::new(storage));
        self
    }

    pub fn with_clipboard(mut self, bytes: &'a mut [u8], staging: &'a mut [u8]) -> Self {
        self.clipboard = Some(ClipboardControl::new(bytes, staging));
        self
    }

    pub fn reset_process(&mut self, process: u32) {
        self.windows.reset_process(process);
        self.events.reset_process(process);
        self.calls.reset_process(process);
        self.discard_viewers(|viewer| viewer.process == process);
        if self.clipboard.as_mut().is_some_and(|clipboard| clipboard.reset_process(process)) {
            self.enqueue_clipboard_draw(0);
        }
    }

    pub fn with_parallel_port(mut self, send: fn(&[u8]) -> Result<usize, u32>) -> Self {
        self.parallel = Some(ParallelPort { send, open: false });
        self
    }

    fn discard_viewers(&mut self, remove: impl Fn(ClipboardOwner) -> bool) {
        let events = &mut self.events;
        let clock = self.message_clock;
        let mut time = None;
        self.viewers.chain.discard(remove, |viewer, removed, next| {
            let time = *time.get_or_insert_with(|| clock().unwrap_or_default());
            events.change_viewer_link(viewer, removed, next, time);
        });
    }

    fn check_registration(&self, process: u32, registration: u32) -> Result<(), u32> {
        if self.windows.owns(process, registration) { Ok(()) } else { Err(EBADF) }
    }

    fn enqueue_clipboard_draw(&mut self, owner: u32) {
        if let (Some(viewer), Ok(time)) = (self.viewers.chain.head(), (self.message_clock)()) {
            self.events.draw_clipboard(viewer, owner, time);
        }
    }

    fn release_window(&mut self, process: u32, window: u32) -> Result<bool, u32> {
        if !self.windows.remove(process, window)? {
            return Ok(false);
        }
        self.events.remove_window(window);
        self.calls.remove_window(window);
        self.discard_viewers(|viewer| viewer.window == window);
        if self.windows.first_published(process).is_none() {
            self.events.reset_process(process);
        }
        Ok(self.clipboard.as_mut().is_some_and(|clipboard| clipboard.window_destroyed(window)))
    }

    fn empty_clipboard(
        &mut self, slot: u8, process: u32, offset: u64, request: [u8; CLIPBOARD_EMPTY_BYTES],
    ) -> Result<usize, u32> {
        let [a, b, c, d, operation] = request;
        let lease = u32::from_le_bytes([a, b, c, d]);
        let clipboard = self.clipboard.as_mut().ok_or(ENOENT)?;
        match operation {
            CLIPBOARD_EMPTY_START if offset == 0 => {
                clipboard.begin_empty(process, lease, slot, |owner| {
                    let message = owner.map(|owner| SessionMessage {
                        process: owner.process, window: owner.window, id: WM_DESTROYCLIPBOARD, wparam: 0, lparam: 0,
                    });
                    self.calls.notify(slot, message, 0)
                })?;
            }
            CLIPBOARD_EMPTY_FINISH => {
                let result = self.calls.result_size(slot);
                if result == 0 || offset != (CLIPBOARD_EMPTY_BYTES + result) as u64 {
                    return Err(EINVAL);
                }
                clipboard.finish_empty(process, lease, slot)?;
            }
            _ => return Err(EINVAL),
        }
        Ok(request.len())
    }

    fn change_clipboard_chain(&mut self, slot: u8, process: u32, window: u32, next: u32) -> Result<(), u32> {
        if self.clipboard.is_none() || !self.windows.owns(process, window) {
            return Err(ENOENT);
        }
        let viewer = ClipboardOwner { process, window };
        let removed = self.viewers.chain.remove(viewer, next, |removed, head| {
            self.calls.notify(slot, head.map(|head| chain_change(head, window, next)), i32::from(removed))
        })?;
        if removed {
            self.events.cancel_viewer_notifications(window);
        }
        Ok(())
    }

    fn call_target(&self, process: u32, bytes: &[u8]) -> Result<SessionMessage, u32> {
        let (target, source) = bytes.split_at_checked(USER_MESSAGE_BYTES).ok_or(EINVAL)?;
        let target = SessionMessage::from_bytes(target.try_into().unwrap());
        if target.window == 0 {
            return Err(EINVAL);
        }
        match source {
            [] if target.id >= WM_USER => (),
            &[a, b, c, d] if matches!(target.id, WM_DRAWCLIPBOARD | WM_CHANGECBCHAIN) => {
                let window = u32::from_le_bytes([a, b, c, d]);
                let viewer = ClipboardOwner { process, window };
                let receiver = ClipboardOwner { process: target.process, window: target.window };
                if !self.windows.owns(process, window) || self.viewers.chain.successor(viewer) != Some(receiver) {
                    return Err(EPERM);
                }
            }
            _ => return Err(EINVAL),
        }
        if !self.windows.owns(target.process, target.window) {
            return Err(ENOENT);
        }
        Ok(target)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum GraphicsNode {
    Standard(DeviceNode),
    Hgc,
    Control,
    FontCatalog,
    FontControl,
    Printer,
    MessageControl,
    MessageOpen(u8),
    Clipboard(bool),
    ClipboardStream { slot: u8, native: bool },
    ClipboardInfo,
    ClipboardViewer,
    ClipboardViewerEdit(u8),
    WindowIdentity,
    WindowRead(u32),
    WindowRelease(u32),
    UserEvent,
    EventRead { process: u32, lease: u32 },
    EventPost,
    UserSend,
    SentRead { process: u32, registration: u32 },
    SentReply { process: u32, registration: u32 },
    SentCall(u8),
}

impl<D: FrameSink> Tree for GraphicsExport<'_, D> {
    type Node = GraphicsNode;

    fn attach(&mut self, user: &[u8], uid: u32, export: &[u8]) -> Result<Self::Node, u32> {
        self.standard.attach(user, uid, export).map(GraphicsNode::Standard)
    }

    fn walk(&mut self, parent: Self::Node, name: &[u8]) -> Result<Self::Node, u32> {
        if let GraphicsNode::Standard(node) = parent {
            if node != DeviceNode::Root {
                return self.standard.walk(node, name).map(GraphicsNode::Standard);
            }
        }
        if parent != GraphicsNode::Standard(DeviceNode::Root) {
            return Err(ENOTDIR);
        }
        match name {
            b"hgc" => Ok(GraphicsNode::Hgc),
            b"hgcctl" => Ok(GraphicsNode::Control),
            b"gdifonts" if self.fonts.is_some() => Ok(GraphicsNode::FontCatalog),
            b"gdifontctl" if self.fonts.is_some() => Ok(GraphicsNode::FontControl),
            b"lpt1" if self.parallel.is_some() => Ok(GraphicsNode::Printer),
            b"usermsg" if self.messages.is_some() => Ok(GraphicsNode::MessageControl),
            b"userclipboard" if self.clipboard.is_some() => Ok(GraphicsNode::Clipboard(false)),
            b"userclipopen" if self.clipboard.is_some() => Ok(GraphicsNode::Clipboard(true)),
            b"userclipinfo" if self.clipboard.is_some() => Ok(GraphicsNode::ClipboardInfo),
            b"userclipview" if self.clipboard.is_some() => Ok(GraphicsNode::ClipboardViewer),
            b"userwindow" => Ok(GraphicsNode::WindowIdentity),
            b"userevent" => Ok(GraphicsNode::UserEvent),
            b"usersend" => Ok(GraphicsNode::UserSend),
            _ => self.standard.walk(DeviceNode::Root, name).map(GraphicsNode::Standard),
        }
    }

    fn qid(&self, node: Self::Node) -> Qid {
        let path = match node {
            GraphicsNode::Standard(node) => return self.standard.qid(node),
            GraphicsNode::Hgc => 2,
            GraphicsNode::Control => 3,
            GraphicsNode::FontCatalog => 4,
            GraphicsNode::FontControl => 5,
            GraphicsNode::Printer => 6,
            GraphicsNode::MessageControl | GraphicsNode::MessageOpen(_) => 7,
            GraphicsNode::Clipboard(false) | GraphicsNode::ClipboardStream { native: false, .. } => 8,
            GraphicsNode::Clipboard(true) | GraphicsNode::ClipboardStream { native: true, .. } => 14,
            GraphicsNode::ClipboardInfo => 9,
            GraphicsNode::WindowIdentity | GraphicsNode::WindowRead(_) | GraphicsNode::WindowRelease(_) => 10,
            GraphicsNode::UserEvent | GraphicsNode::EventRead { .. } | GraphicsNode::EventPost => 11,
            GraphicsNode::ClipboardViewer | GraphicsNode::ClipboardViewerEdit(_) => 12,
            GraphicsNode::UserSend | GraphicsNode::SentRead { .. } | GraphicsNode::SentReply { .. } | GraphicsNode::SentCall(_) => 13,
        };
        Qid {
            kind: 0,
            version: 0,
            path,
        }
    }

    fn stat(&self, node: Self::Node) -> Stat {
        let mode = match node {
            GraphicsNode::Standard(node) => return self.standard.stat(node),
            GraphicsNode::Hgc | GraphicsNode::Control => S_IFCHR | 0o200,
            GraphicsNode::FontCatalog => S_IFCHR | 0o444,
            GraphicsNode::FontControl | GraphicsNode::Printer => S_IFCHR | 0o222,
            GraphicsNode::MessageControl | GraphicsNode::MessageOpen(_) => S_IFCHR | 0o666,
            GraphicsNode::Clipboard(_) | GraphicsNode::ClipboardStream { .. } => S_IFCHR | 0o666,
            GraphicsNode::ClipboardInfo => S_IFCHR | 0o444,
            GraphicsNode::ClipboardViewer | GraphicsNode::ClipboardViewerEdit(_) => S_IFCHR | 0o666,
            GraphicsNode::WindowIdentity | GraphicsNode::WindowRead(_) | GraphicsNode::WindowRelease(_) => S_IFCHR | 0o666,
            GraphicsNode::UserEvent | GraphicsNode::EventRead { .. } | GraphicsNode::EventPost => S_IFCHR | 0o666,
            GraphicsNode::UserSend | GraphicsNode::SentRead { .. } | GraphicsNode::SentReply { .. } | GraphicsNode::SentCall(_) => S_IFCHR | 0o666,
        };
        let mut stat = Stat::device(0, self.qid(node).path, mode);
        stat.st_rdev = match node {
            GraphicsNode::UserEvent | GraphicsNode::EventRead { .. } | GraphicsNode::EventPost => USER_EVENT_RDEV,
            GraphicsNode::UserSend | GraphicsNode::SentRead { .. } | GraphicsNode::SentReply { .. } | GraphicsNode::SentCall(_) => USER_SEND_RDEV,
            _ => stat.st_rdev,
        };
        stat
    }

    fn getattr(&self, node: Self::Node) -> Result<Stat, u32> {
        match node {
            GraphicsNode::Standard(node) => self.standard.getattr(node),
            _ => Ok(self.stat(node)),
        }
    }

    fn setattr(&mut self, node: Self::Node, request: super::SetAttributes, writable: Option<bool>) -> Result<(), u32> {
        let GraphicsNode::Standard(node) = node else { return Err(crate::EROFS); };
        self.standard.setattr(node, request, writable)
    }

    fn stat_open(&self, node: Self::Node, io_node: Self::Node) -> Result<Stat, u32> {
        if let (GraphicsNode::Standard(node), GraphicsNode::Standard(io)) = (node, io_node) {
            return self.standard.stat_open(node, io);
        }
        let mut stat = self.stat(node);
        stat.st_size = match io_node {
            GraphicsNode::EventRead { process, lease } => {
                self.check_registration(process, lease)?;
                self.events.pending_bytes(process) as i64
            }
            GraphicsNode::SentRead { process, registration } => {
                self.check_registration(process, registration)?;
                self.calls.pending_bytes(process) as i64
            }
            GraphicsNode::SentCall(slot) => {
                let (process, registration) = self.calls.sender(slot)?;
                self.check_registration(process, registration)?;
                self.calls.result_size(slot) as i64
            }
            _ => stat.st_size,
        };
        Ok(stat)
    }

    fn read_link(&mut self, _node: Self::Node, _output: &mut [u8]) -> Result<usize, u32> {
        Err(EINVAL)
    }

    fn open(&mut self, node: Self::Node, flags: u32) -> Result<(), u32> {
        match node {
            GraphicsNode::Standard(node) => self.standard.open(node, flags),
            GraphicsNode::Control if flags == O_WRONLY => Ok(()),
            GraphicsNode::Control => Err(EACCES),
            GraphicsNode::FontCatalog if flags == O_RDONLY => {
                self.fonts.as_mut().ok_or(ENOENT)?.open_reader()
            }
            GraphicsNode::FontControl if flags == O_WRONLY => {
                self.fonts.as_mut().ok_or(ENOENT)?.open_writer()
            }
            GraphicsNode::Printer if flags == O_WRONLY => {
                let port = self.parallel.as_mut().ok_or(ENOENT)?;
                if port.open {
                    return Err(EBUSY);
                }
                port.open = true;
                Ok(())
            }
            GraphicsNode::FontCatalog | GraphicsNode::FontControl | GraphicsNode::Printer => {
                Err(EACCES)
            }
            GraphicsNode::MessageControl | GraphicsNode::MessageOpen(_) => Err(EACCES),
            GraphicsNode::ClipboardInfo if flags == O_RDONLY => Ok(()),
            GraphicsNode::Clipboard(_) | GraphicsNode::ClipboardStream { .. } | GraphicsNode::ClipboardInfo => Err(EACCES),
            GraphicsNode::ClipboardViewer if flags == O_RDONLY => Ok(()),
            GraphicsNode::ClipboardViewer | GraphicsNode::ClipboardViewerEdit(_) => Err(EACCES),
            GraphicsNode::WindowIdentity | GraphicsNode::WindowRead(_) | GraphicsNode::WindowRelease(_) => Err(EACCES),
            GraphicsNode::UserEvent | GraphicsNode::EventRead { .. } | GraphicsNode::EventPost => Err(EACCES),
            GraphicsNode::UserSend | GraphicsNode::SentRead { .. } | GraphicsNode::SentReply { .. } | GraphicsNode::SentCall(_) => Err(EACCES),
            GraphicsNode::Hgc if flags != O_WRONLY => Err(EACCES),
            GraphicsNode::Hgc if self.writer.is_some() || !self.display.graphics_mode() => {
                Err(EBUSY)
            }
            GraphicsNode::Hgc => {
                self.writer = Some(0);
                Ok(())
            }
        }
    }

    fn open_io(&mut self, node: Self::Node, flags: u32, process: u32) -> Result<Self::Node, u32> {
        if let GraphicsNode::Standard(node) = node {
            return self.standard.open_io(node, flags, process).map(GraphicsNode::Standard);
        }
        if node == GraphicsNode::MessageControl && flags == O_RDWR {
            let slot = self.messages.as_mut().ok_or(ENOENT)?.open()?;
            return Ok(GraphicsNode::MessageOpen(slot));
        }
        if let GraphicsNode::Clipboard(native) = node {
            if flags != O_RDWR {
                return Err(EACCES);
            }
            let slot = self.clipboard.as_mut().ok_or(ENOENT)?.open(process, native)?;
            return Ok(GraphicsNode::ClipboardStream { slot, native });
        }
        if node == GraphicsNode::ClipboardViewer && flags == O_RDWR {
            return self.viewers.open(process, &self.windows).map(GraphicsNode::ClipboardViewerEdit);
        }
        if node == GraphicsNode::WindowIdentity {
            return match flags {
                O_RDONLY => self.windows.reserve(process).map(GraphicsNode::WindowRead),
                O_WRONLY if process != 0 => Ok(GraphicsNode::WindowRelease(process)),
                O_WRONLY => Err(EPERM),
                _ => Err(EACCES),
            };
        }
        if node == GraphicsNode::UserEvent {
            if process == 0 {
                return Err(EPERM);
            }
            return match flags {
                O_RDONLY => {
                    let lease = self.windows.first_published(process).ok_or(ENOENT)?;
                    Ok(GraphicsNode::EventRead { process, lease })
                }
                O_WRONLY => Ok(GraphicsNode::EventPost),
                _ => Err(EACCES),
            };
        }
        if node == GraphicsNode::UserSend {
            if process == 0 {
                return Err(EPERM);
            }
            let registration = self.windows.first_published(process).ok_or(ENOENT)?;
            return match flags {
                O_RDONLY => Ok(GraphicsNode::SentRead { process, registration }),
                O_WRONLY => Ok(GraphicsNode::SentReply { process, registration }),
                O_RDWR => self.calls.open(process, registration).map(GraphicsNode::SentCall),
                _ => Err(EACCES),
            };
        }
        self.open(node, flags)?;
        Ok(node)
    }

    fn read(&mut self, node: Self::Node, offset: u64, output: &mut [u8]) -> Result<usize, u32> {
        match node {
            GraphicsNode::FontCatalog => {
                Ok(self.fonts.as_ref().ok_or(ENOENT)?.read(offset, output))
            }
            GraphicsNode::Standard(node) => self.standard.read(node, offset, output),
            GraphicsNode::MessageOpen(slot) => {
                self.messages.as_ref().ok_or(ENOENT)?.read(slot, offset, output)
            }
            GraphicsNode::ClipboardStream { slot, .. } => self.clipboard.as_mut().ok_or(ENOENT)?.read(slot, offset, output),
            GraphicsNode::ClipboardInfo => self.clipboard.as_ref().ok_or(ENOENT)?.read_info(offset, output),
            GraphicsNode::ClipboardViewer => self.viewers.read_head(offset, output),
            GraphicsNode::ClipboardViewerEdit(index) => self.viewers.read(index, offset, output),
            GraphicsNode::WindowRead(id) if offset == 0 => {
                let result = output.get_mut(..4).ok_or(EINVAL)?;
                self.windows.publish(id)?;
                result.copy_from_slice(&id.to_le_bytes());
                Ok(4)
            }
            GraphicsNode::WindowRead(_) => Ok(0),
            GraphicsNode::EventRead { process, lease } => {
                self.check_registration(process, lease)?;
                let result = output.get_mut(..POSTED_USER_MESSAGE_BYTES).ok_or(EINVAL)?;
                result.copy_from_slice(&self.events.take(process)?.to_bytes());
                Ok(result.len())
            }
            GraphicsNode::SentRead { process, registration } => {
                self.check_registration(process, registration)?;
                let record = output.get_mut(..USER_CALL_BYTES).ok_or(EINVAL)?;
                let (token, message) = self.calls.receive(process)?;
                record[..4].copy_from_slice(&token.to_le_bytes());
                record[4..].copy_from_slice(&message.to_bytes());
                Ok(record.len())
            }
            GraphicsNode::SentCall(slot) => {
                let (process, registration) = self.calls.sender(slot)?;
                self.check_registration(process, registration)?;
                let record = output.get_mut(..self.calls.result_size(slot)).ok_or(EINVAL)?;
                match self.calls.result(slot)? {
                    CallResult::Returned(errno, result) => {
                        debug_assert_eq!(record.len(), USER_RESULT_BYTES);
                        record[..4].copy_from_slice(&errno.to_le_bytes());
                        record[4..].copy_from_slice(&result.to_le_bytes());
                    }
                    CallResult::Local(message) => record.copy_from_slice(&message.to_bytes()),
                }
                Ok(record.len())
            }
            _ => Err(EBADF),
        }
    }

    fn write(&mut self, node: Self::Node, offset: u64, bytes: &[u8]) -> Result<usize, u32> {
        if let GraphicsNode::ClipboardStream { slot, .. } = node {
            let windows = &self.windows;
            return self.clipboard.as_mut().ok_or(ENOENT)?.write(slot, offset, bytes, |process, id| windows.owns(process, id));
        }
        if let GraphicsNode::ClipboardViewerEdit(index) = node {
            let owner = self.clipboard.as_ref().ok_or(ENOENT)?.owner_window();
            return self.viewers.write(index, offset, bytes, &self.windows, &mut self.events, owner, self.message_clock);
        }
        if let GraphicsNode::WindowRelease(process) = node {
            if offset != 0 {
                return Err(EINVAL);
            }
            let window = u32::from_le_bytes(bytes.try_into().map_err(|_| EINVAL)?);
            if self.release_window(process, window)? {
                self.enqueue_clipboard_draw(0);
            }
            return Ok(bytes.len());
        }
        if node == GraphicsNode::EventPost {
            let message = SessionMessage::from_bytes(bytes.try_into().map_err(|_| EINVAL)?);
            // Reserved messages may carry local handles or driver state.
            if message.id < WM_USER {
                return Err(EINVAL);
            }
            let exists = if message.window == 0 {
                self.windows.first_published(message.process).is_some()
            } else {
                self.windows.owns(message.process, message.window)
            };
            if !exists {
                return Err(ENOENT);
            }
            self.events.post(message, (self.message_clock)()?)?;
            return Ok(bytes.len());
        }
        if let GraphicsNode::SentCall(slot) = node {
            let (process, registration) = self.calls.sender(slot)?;
            self.check_registration(process, registration)?;
            if let Ok(request) = <[u8; CLIPBOARD_EMPTY_BYTES]>::try_from(bytes) {
                return self.empty_clipboard(slot, process, offset, request);
            }
            if offset != 0 {
                return Err(EINVAL);
            }
            if bytes.len() == USER_WINDOW_RELEASE_BYTES {
                let window = u32::from_le_bytes(bytes[..4].try_into().unwrap());
                let retained = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
                if bytes[8..] != USER_WINDOW_RELEASE.to_le_bytes() || window == retained {
                    return Err(EINVAL);
                }
                self.check_registration(process, retained)?;
                self.calls.begin_window_release(slot, retained)?;
                if self.release_window(process, window)? {
                    if let Some(viewer) = self.viewers.chain.head() {
                        self.calls.notify_window_released(slot, SessionMessage {
                            process: viewer.process, window: viewer.window, id: WM_DRAWCLIPBOARD, wparam: 0, lparam: 0,
                        });
                    }
                }
            } else if bytes.len() == CLIPBOARD_RENDER_BYTES && bytes[8] == CLIPBOARD_RENDER_REQUEST {
                let lease = u32::from_le_bytes(bytes[..4].try_into().unwrap());
                let format = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
                let clipboard = self.clipboard.as_mut().ok_or(ENOENT)?;
                clipboard.begin_render(process, lease, slot, format, |owner| {
                    let message = owner.map(|owner| SessionMessage {
                        process: owner.process, window: owner.window, id: WM_RENDERFORMAT, wparam: format, lparam: 0,
                    });
                    self.calls.notify(slot, message, 0)
                })?;
            } else if let Ok(lease) = <[u8; 4]>::try_from(bytes) {
                let lease = u32::from_le_bytes(lease);
                self.clipboard.as_ref().ok_or(ENOENT)?.check_lease(process, lease)?;
                self.calls.arm_clipboard_close(slot, lease)?;
            } else if bytes.len() == USER_VIEWER_REMOVE_BYTES {
                let window = u32::from_le_bytes(bytes[..4].try_into().unwrap());
                let next = u32::from_le_bytes(bytes[4..].try_into().unwrap());
                self.change_clipboard_chain(slot, process, window, next)?;
            } else {
                let message = self.call_target(process, bytes)?;
                if bytes.len() == USER_VIEWER_SEND_BYTES {
                    self.calls.notify(slot, Some(message), 0)?;
                } else {
                    self.calls.initiate(slot, message)?;
                }
            }
            return Ok(bytes.len());
        }
        if let GraphicsNode::SentReply { process, registration } = node {
            self.check_registration(process, registration)?;
            if offset != 0 || bytes.len() != USER_REPLY_BYTES {
                return Err(EINVAL);
            }
            let [token, errno, value] = core::array::from_fn(|i| {
                u32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap())
            });
            self.calls.reply(process, token, errno, value as i32)?;
            return Ok(bytes.len());
        }
        if let GraphicsNode::MessageOpen(slot) = node {
            return self.messages.as_mut().ok_or(ENOENT)?.write(slot, offset, bytes);
        }
        if let GraphicsNode::Standard(node) = node {
            return self.standard.write(node, offset, bytes);
        }
        if node == GraphicsNode::Printer {
            let port = self
                .parallel
                .as_ref()
                .filter(|port| port.open)
                .ok_or(EBADF)?;
            return (port.send)(bytes);
        }
        if node == GraphicsNode::FontControl {
            return self.fonts.as_mut().ok_or(ENOENT)?.write(offset, bytes);
        }
        if node == GraphicsNode::Control {
            match *bytes {
                [] => return Ok(0),
                [command] if command == HgcControl::Blank as u8 => {
                    self.display.set_output_enabled(false);
                }
                [command] if command == HgcControl::Unblank as u8 => {
                    self.display.set_output_enabled(true);
                }
                [command]
                    if command == HgcControl::Text as u8
                        || command == HgcControl::Graphics as u8 =>
                {
                    if self.writer.is_some() {
                        return Err(EBUSY);
                    }
                    self.display
                        .set_graphics_mode(command == HgcControl::Graphics as u8);
                }
                _ => return Err(EINVAL),
            }
            return Ok(1);
        }
        if node != GraphicsNode::Hgc || self.writer.is_none() {
            return Err(EBADF);
        }
        if self.writer != Some(offset) {
            return Err(EINVAL);
        }
        let position = (offset % HGC_FRAME_BYTES as u64) as usize;
        let count = bytes.len().min(HGC_FRAME_BYTES - position);
        let next = offset.checked_add(count as u64).ok_or(EOVERFLOW)?;
        self.display.stage(position, &bytes[..count]);
        if position + count == HGC_FRAME_BYTES {
            self.display.present();
        }
        self.writer = Some(next);
        Ok(count)
    }

    fn append(&mut self, node: Self::Node, input: &[u8]) -> Result<usize, u32> {
        match node {
            GraphicsNode::Standard(node) => self.standard.append(node, input),
            _ => Err(crate::EROFS),
        }
    }

    fn pty_read_state(&self, node: Self::Node) -> Result<Option<crate::pty::PtyReadState>, u32> {
        let GraphicsNode::Standard(node) = node else { return Err(crate::ENOTTY) };
        self.standard.pty_read_state(node)
    }

    fn pty_attrs(
        &mut self, node: Self::Node, change: Option<(u32, crate::termios::Termios)>,
    ) -> Result<crate::termios::Termios, u32> {
        let GraphicsNode::Standard(node) = node else { return Err(crate::ENOTTY) };
        self.standard.pty_attrs(node, change)
    }

    fn pty_peek(&mut self, node: Self::Node, output: &mut [u8]) -> Result<usize, u32> {
        let GraphicsNode::Standard(node) = node else { return Err(crate::ENOTTY) };
        self.standard.pty_peek(node, output)
    }

    fn pty_control(&mut self, node: Self::Node, control: crate::pty::PtyControl) -> Result<u32, u32> {
        let GraphicsNode::Standard(node) = node else { return Err(crate::ENOTTY) };
        self.standard.pty_control(node, control)
    }

    fn close(&mut self, node: Self::Node) {
        match node {
            GraphicsNode::Standard(node) => self.standard.close(node),
            GraphicsNode::Hgc => self.writer = None,
            GraphicsNode::FontCatalog => self.fonts.as_mut().unwrap().close_reader(),
            GraphicsNode::FontControl => self.fonts.as_mut().unwrap().close_writer(),
            GraphicsNode::Printer => self.parallel.as_mut().unwrap().open = false,
            GraphicsNode::MessageOpen(slot) => self.messages.as_mut().unwrap().close(slot),
            GraphicsNode::ClipboardStream { slot, .. } => {
                let clipboard = self.clipboard.as_mut().unwrap();
                let Some((lease, dirty, empty_call)) = clipboard.close(slot) else { return };
                if let Some(slot) = empty_call {
                    self.calls.cancel(slot);
                }
                let viewer = self.viewers.chain.head().filter(|_| dirty);
                let owner = clipboard.owner_window();
                let message = viewer.map(|viewer| SessionMessage {
                    process: viewer.process, window: viewer.window, id: WM_DRAWCLIPBOARD, wparam: owner, lparam: 0,
                });
                if !self.calls.clipboard_closed(lease, message) && dirty {
                    self.enqueue_clipboard_draw(owner);
                }
            }
            GraphicsNode::ClipboardViewerEdit(index) => self.viewers.close(index),
            GraphicsNode::SentCall(slot) => {
                if let Some(clipboard) = self.clipboard.as_mut() {
                    clipboard.cancel_call(slot);
                }
                self.calls.close(slot);
            }
            GraphicsNode::WindowRead(id) => self.windows.cancel_reservation(id),
            _ => (),
        }
    }

    fn stat_fs(&mut self, _: Self::Node) -> Result<super::StatFs, u32> {
        let mut children = 0;
        self.visit_directory(GraphicsNode::Standard(DeviceNode::Root), 0, |_| {
            children += 1;
            true
        })?;
        Ok(super::devices::device_statistics(children))
    }

    fn visit_directory(
        &mut self,
        node: Self::Node,
        offset: u64,
        mut visit: impl FnMut(DirectoryEntry<'_>) -> bool,
    ) -> Result<(), u32> {
        if node != GraphicsNode::Standard(DeviceNode::Root) {
            return match node {
                GraphicsNode::Standard(node) => self.standard.visit_directory(node, offset, visit),
                _ => Err(ENOTDIR),
            };
        }
        let entries: [Option<(GraphicsNode, &[u8])>; 13] = [
            Some((GraphicsNode::Hgc, b"hgc")),
            Some((GraphicsNode::Control, b"hgcctl")),
            self.fonts
                .as_ref()
                .map(|_| (GraphicsNode::FontCatalog, b"gdifonts".as_slice())),
            self.fonts
                .as_ref()
                .map(|_| (GraphicsNode::FontControl, b"gdifontctl".as_slice())),
            self.parallel
                .as_ref()
                .map(|_| (GraphicsNode::Printer, b"lpt1".as_slice())),
            self.messages
                .as_ref()
                .map(|_| (GraphicsNode::MessageControl, b"usermsg".as_slice())),
            self.clipboard
                .as_ref()
                .map(|_| (GraphicsNode::Clipboard(false), b"userclipboard".as_slice())),
            self.clipboard
                .as_ref()
                .map(|_| (GraphicsNode::Clipboard(true), b"userclipopen".as_slice())),
            self.clipboard
                .as_ref()
                .map(|_| (GraphicsNode::ClipboardInfo, b"userclipinfo".as_slice())),
            self.clipboard
                .as_ref()
                .map(|_| (GraphicsNode::ClipboardViewer, b"userclipview".as_slice())),
            Some((GraphicsNode::WindowIdentity, b"userwindow")),
            Some((GraphicsNode::UserEvent, b"userevent")),
            Some((GraphicsNode::UserSend, b"usersend")),
        ];
        let standard = self.standard.children()
            .map(|node| (GraphicsNode::Standard(node), node.name()));
        let max_offset = (entries.len() + self.standard.children().count()) as u64;
        for (index, (node, name)) in entries
            .into_iter()
            .flatten()
            .chain(standard)
            .enumerate()
            .skip(offset.min(max_offset) as usize)
        {
            if !visit(DirectoryEntry {
                qid: self.qid(node),
                next: index as u64 + 1,
                kind: if self.qid(node).kind == 0x80 { crate::dirent::DT_DIR } else { DT_CHR },
                name,
            }) {
                break;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::EPERM;
    use super::*;
    use crate::ninep::{Client, Fid, Session, Walk};
    use core::cell::Cell;

    struct Probe<'a> {
        visible: &'a Cell<(u8, u8)>,
        enabled: &'a Cell<bool>,
        graphics: bool,
        staging: [u8; HGC_FRAME_BYTES],
    }

    impl FrameSink for Probe<'_> {
        fn stage(&mut self, offset: usize, bytes: &[u8]) {
            self.staging[offset..offset + bytes.len()].copy_from_slice(bytes);
        }

        fn present(&mut self) {
            self.visible
                .set((self.staging[0], self.staging[HGC_FRAME_BYTES - 1]));
        }

        fn set_output_enabled(&mut self, enabled: bool) {
            self.enabled.set(enabled);
        }

        fn graphics_mode(&self) -> bool {
            self.graphics
        }

        fn set_graphics_mode(&mut self, graphics: bool) {
            self.graphics = graphics;
            self.enabled.set(true);
        }
    }

    fn walk(
        client: &mut Client<'_, impl FnMut(&mut [u8], usize) -> Result<usize, u32>>,
        root: Fid,
    ) -> Fid {
        match client.walk(root, &[b"hgc"]).unwrap() {
            Walk::Complete { fid, .. } => fid,
            other => panic!("unexpected walk result {other:?}"),
        }
    }

    #[test]
    fn window_release_reanchors_the_call_before_removing_the_owner() {
        use crate::ninep::ClipboardCommand;

        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut bytes = [0; 8];
        let mut staging = [0; 8];
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(19)).with_clipboard(&mut bytes, &mut staging);
        let owner = export.windows.reserve(10).unwrap();
        let viewer = export.windows.reserve(10).unwrap();
        let foreign = export.windows.reserve(20).unwrap();
        for id in [owner, viewer, foreign] {
            export.windows.publish(id).unwrap();
        }
        let fd = export.open_io(GraphicsNode::Clipboard(false), O_RDWR, 10).unwrap();
        let [a, b, c, d] = owner.to_le_bytes();
        assert_eq!(export.write(fd, 0, &[ClipboardCommand::Open as u8, a, b, c, d]), Ok(5));
        assert_eq!(export.write(fd, 5, &[ClipboardCommand::Empty as u8]), Ok(1));
        assert_eq!(export.write(fd, 6, &[ClipboardCommand::Defer as u8, 2, 0, 0, 0]), Ok(5));
        export.close(fd);
        export.viewers.chain.add(ClipboardOwner { process: 10, window: viewer }, || Ok(())).unwrap();

        let call = export.open_io(GraphicsNode::UserSend, O_RDWR, 10).unwrap();
        let mut request = [0; USER_WINDOW_RELEASE_BYTES];
        request[..4].copy_from_slice(&owner.to_le_bytes());
        request[8..].copy_from_slice(&USER_WINDOW_RELEASE.to_le_bytes());
        request[4..8].copy_from_slice(&foreign.to_le_bytes());
        assert_eq!(export.write(call, 0, &request), Err(EBADF));
        assert!(export.windows.owns(10, owner));
        request[4..8].copy_from_slice(&viewer.to_le_bytes());
        assert_eq!(export.write(call, 0, &request), Ok(request.len()));
        assert!(!export.windows.owns(10, owner));
        let mut reply = [0; USER_MESSAGE_BYTES];
        assert_eq!(export.read(call, request.len() as u64, &mut reply), Ok(reply.len()));
        assert_eq!(SessionMessage::from_bytes(reply), SessionMessage {
            process: 10, window: viewer, id: WM_DRAWCLIPBOARD, wparam: 0, lparam: 0,
        });
        export.close(call);

        let call = export.open_io(GraphicsNode::UserSend, O_RDWR, 10).unwrap();
        assert_eq!(export.write(call, 0, &request), Ok(request.len()));
        let mut reply = [0xff; USER_RESULT_BYTES];
        assert_eq!(export.read(call, request.len() as u64, &mut reply), Ok(reply.len()));
        assert_eq!(reply, [0; USER_RESULT_BYTES]);
        export.close(call);

        let call = export.open_io(GraphicsNode::UserSend, O_RDWR, 10).unwrap();
        request[..4].copy_from_slice(&foreign.to_le_bytes());
        assert_eq!(export.write(call, 0, &request), Err(EPERM));
        assert!(export.windows.owns(20, foreign));
    }

    #[test]
    fn posted_messages_preserve_records_and_revoke_read_leases() {
        use crate::EAGAIN;
        use crate::ninep::{PostedSessionMessage, USER_MESSAGE_BYTES};
        use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

        static NOW: AtomicU32 = AtomicU32::new(u32::MAX);

        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(NOW.load(Relaxed)));
        let register = |export: &mut GraphicsExport<'_, _>, process| {
            let handle = export.open_io(GraphicsNode::WindowIdentity, O_RDONLY, process).unwrap();
            let mut id = [0; 4];
            assert_eq!(export.read(handle, 0, &mut id), Ok(4));
            u32::from_le_bytes(id)
        };
        let window = register(&mut export, 10);
        register(&mut export, 20);
        assert_eq!(export.open_io(GraphicsNode::UserEvent, O_RDONLY, 0).err(), Some(EPERM));
        assert_eq!(export.open_io(GraphicsNode::UserEvent, O_RDONLY, 30).err(), Some(ENOENT));
        let post = export.open_io(GraphicsNode::UserEvent, O_WRONLY, 20).unwrap();
        let reader = export.open_io(GraphicsNode::UserEvent, O_RDONLY, 10).unwrap();
        let other = export.open_io(GraphicsNode::UserEvent, O_RDONLY, 20).unwrap();
        let message = SessionMessage { process: 10, window, id: WM_USER, wparam: 0, lparam: -1 };
        assert_eq!(export.write(post, 0, &message.to_bytes()[..19]), Err(EINVAL));
        for wparam in 0..64 {
            let pending = SessionMessage { wparam, ..message };
            assert_eq!(export.write(post, 0, &pending.to_bytes()), Ok(USER_MESSAGE_BYTES));
        }
        assert_eq!(export.write(post, 0, &message.to_bytes()), Err(EAGAIN));
        NOW.store(0, Relaxed);
        let mut record = [0; POSTED_USER_MESSAGE_BYTES];
        assert_eq!(export.read(other, 0, &mut record), Err(EAGAIN));
        assert_eq!(export.read(reader, 0, &mut record[..USER_MESSAGE_BYTES]), Err(EINVAL));
        assert_eq!(export.read(reader, 0, &mut record), Ok(POSTED_USER_MESSAGE_BYTES));
        assert_eq!(PostedSessionMessage::from_bytes(record), PostedSessionMessage { message, time: u32::MAX });

        let another = register(&mut export, 10);
        let app = SessionMessage { window: 0, ..message };
        assert_eq!(export.write(post, 0, &app.to_bytes()), Ok(USER_MESSAGE_BYTES));
        let release = export.open_io(GraphicsNode::WindowIdentity, O_WRONLY, 10).unwrap();
        assert_eq!(export.write(release, 0, &window.to_le_bytes()), Ok(4));
        assert_eq!(export.read(reader, 0, &mut record), Err(EBADF));
        let reader = export.open_io(GraphicsNode::UserEvent, O_RDONLY, 10).unwrap();
        assert_eq!(export.read(reader, 0, &mut record), Ok(POSTED_USER_MESSAGE_BYTES));
        assert_eq!(PostedSessionMessage::from_bytes(record), PostedSessionMessage { message: app, time: 0 });
        assert_eq!(export.read(reader, 0, &mut record), Err(EAGAIN));

        assert_eq!(export.write(post, 0, &SessionMessage { window: another, ..message }.to_bytes()), Ok(USER_MESSAGE_BYTES));
        export.reset_process(10);
        register(&mut export, 10);
        assert_eq!(export.read(reader, 0, &mut record), Err(EBADF));
        let reader = export.open_io(GraphicsNode::UserEvent, O_RDONLY, 10).unwrap();
        assert_eq!(export.read(reader, 0, &mut record), Err(EAGAIN));
    }

    #[test]
    fn registered_messages_share_names_and_keep_replies_on_the_open_fid() {
        const MSIZE: usize = 512;
        let mut names = [0; 1024];
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(0)).with_registered_messages(&mut names);
        let mut server = Session::new(export, MSIZE as u32);
        let mut buffer = [0; MSIZE];
        let mut client = Client::new(&mut buffer, |output: &mut [u8], length| {
            let mut input = [0; MSIZE];
            input[..length].copy_from_slice(&output[..length]);
            server.handle(&input[..length], output).map_err(|_| EINVAL)
        });
        client.negotiate().unwrap();
        let (root, _) = client.attach(0, b"root", b"").unwrap();
        let mut walk = || {
            let Walk::Complete { fid, .. } = client.walk(root, &[b"usermsg"]).unwrap() else {
                panic!("missing message registration device");
            };
            fid
        };
        let a = walk();
        let b = walk();
        let lookup = walk();
        let missing = walk();
        assert_eq!(client.open(a, O_RDONLY), Err(EACCES));
        let first = client.open(a, O_RDWR).unwrap();
        let second = client.open(b, O_RDWR).unwrap();
        let lookup_file = client.open(lookup, O_RDWR).unwrap();
        let missing_file = client.open(missing, O_RDWR).unwrap();
        let mut reply = [0; 4];
        assert_eq!(client.read(first, 0, &mut reply), Err(EINVAL));
        assert_eq!(client.write(first, 0, b"bad\0name"), Err(EINVAL));
        assert_eq!(client.write(first, 0, b"Name/\xe4"), Ok(6));
        assert_eq!(client.write(missing_file, 0, &crate::ninep::clipboard_name_request(0xc001)), Ok(5));
        assert_eq!(client.write(second, 0, b"other"), Ok(5));
        assert_eq!(client.write(lookup_file, 0, &[0, 1]), Err(EINVAL));
        let command = crate::ninep::clipboard_name_request(0xc000);
        assert_eq!(client.write(lookup_file, 0, &command), Ok(command.len()));
        assert_eq!(client.write(first, 0, b"again"), Err(EINVAL));
        assert_eq!(client.read(second, 5, &mut reply), Ok(4));
        assert_eq!(u32::from_le_bytes(reply), 0xc001);
        assert_eq!(client.read(missing_file, 5, &mut reply), Ok(0));
        assert_eq!(client.read(first, 6, &mut reply[..1]), Ok(1));
        assert_eq!(client.read(first, 7, &mut reply[1..]), Ok(3));
        assert_eq!(u32::from_le_bytes(reply), 0xc000);
        assert_eq!(client.read(first, 10, &mut reply), Ok(0));
        let mut name = [0; 8];
        assert_eq!(client.read(lookup_file, 5, &mut name[..2]), Ok(2));
        assert_eq!(client.read(lookup_file, 7, &mut name[2..]), Ok(4));
        assert_eq!(&name[..6], b"Name/\xe4");
        assert_eq!(client.read(lookup_file, 11, &mut name), Ok(0));
        client.clunk(a).unwrap();

        let Walk::Complete { fid, .. } = client.walk(root, &[b"usermsg"]).unwrap() else {
            panic!("missing message registration device");
        };
        let again = client.open(fid, O_RDWR).unwrap();
        assert_eq!(client.read(again, 6, &mut reply), Err(EINVAL));
        assert_eq!(client.write(again, 0, b"NAME/\xc4"), Ok(6));
        assert_eq!(client.read(again, 6, &mut reply), Ok(4));
        assert_eq!(u32::from_le_bytes(reply), 0xc000);
    }

    #[test]
    fn clipboard_uses_the_open_fids_authenticated_process() {
        const MSIZE: usize = 512;
        let mut state = [0; 8];
        let mut staging = [0; 8];
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(false);
        let mut server = Session::new(GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(0)).with_clipboard(&mut state, &mut staging), MSIZE as u32);
        let process = Cell::new(0);
        let mut frame = [0; MSIZE];
        let mut client = Client::new(&mut frame, |buffer: &mut [u8], size| {
            let mut input = [0; MSIZE];
            input[..size].copy_from_slice(&buffer[..size]);
            server.handle_for_process(&input[..size], buffer, process.get()).map_err(|_| EINVAL)
        });
        client.negotiate().unwrap();
        let (root, _) = client.attach(0, b"root", b"").unwrap();
        let Walk::Complete { fid, .. } = client.walk(root, &[b"userclipboard"]).unwrap() else {
            panic!("missing clipboard");
        };
        assert_eq!(client.open(fid, O_RDWR), Err(EPERM));
        process.set(77);
        let clipboard = client.open(fid, O_RDWR).unwrap();
        let Walk::Complete { fid, .. } = client.walk(root, &[b"userwindow"]).unwrap() else {
            panic!("missing window registry");
        };
        let reserved = client.open(fid, O_RDONLY).unwrap();
        let mut id = [0; 4];
        assert_eq!(client.read(reserved, 0, &mut id), Ok(4));
        client.clunk(fid).unwrap();
        process.set(88);
        assert_eq!(client.write(clipboard, 0, &[1, 66, 0, 0, 0, 42, 0, 0, 0]), Err(EINVAL));
        assert_eq!(client.write(clipboard, 0, &[1, 42, 0, 0, 0]), Err(ENOENT));
        let [a, b, c, d] = id;
        assert_eq!(client.write(clipboard, 0, &[1, a, b, c, d]), Ok(5));
        assert_eq!(client.write(clipboard, 5, &[2]), Ok(1));

        let Walk::Complete { fid, .. } = client.walk(root, &[b"userclipinfo"]).unwrap() else {
            panic!("missing clipboard metadata");
        };
        let info = client.open(fid, O_RDONLY).unwrap();
        let mut record = [0; 12];
        assert_eq!(client.read(info, 0, &mut record), Ok(12));
        assert_eq!(record, [77, 0, 0, 0, a, b, c, d, 0, 0, 0, 0]);

        let Walk::Complete { fid, .. } = client.walk(root, &[b"userwindow"]).unwrap() else {
            panic!("missing window registry");
        };
        let writer = client.open(fid, O_WRONLY).unwrap();
        assert_eq!(client.write(writer, 0, &id), Err(EPERM));
        client.clunk(fid).unwrap();
        process.set(77);
        let Walk::Complete { fid, .. } = client.walk(root, &[b"userwindow"]).unwrap() else {
            panic!("missing window registry");
        };
        let writer = client.open(fid, O_WRONLY).unwrap();
        assert_eq!(client.write(writer, 0, &id), Ok(4));
        assert_eq!(client.write(clipboard, 6, &[2]), Ok(1));
        assert_eq!(client.read(info, 0, &mut record), Ok(12));
        assert_eq!(record, [0; 12]);
    }

    #[test]
    fn write_publishes_only_complete_frames_and_clunk_releases_writer() {
        const MSIZE: usize = 512;
        let visible = Cell::new((0, 0));
        let enabled = Cell::new(true);
        let invalid_count = Cell::new(false);
        let export = GraphicsExport::new(Probe {
            visible: &visible,
            enabled: &enabled,
            graphics: true,
            staging: [0; HGC_FRAME_BYTES],
        }, || Ok(0));
        let mut server = Session::new(export, MSIZE as u32);
        let mut storage = [0; MSIZE];
        let mut client = Client::new(&mut storage, |buffer: &mut [u8], input_len| {
            let mut input = [0; MSIZE];
            input[..input_len].copy_from_slice(&buffer[..input_len]);
            if invalid_count.replace(false) {
                assert_eq!(input[4], super::super::wire::TWRITE);
                input[19..23].copy_from_slice(&u32::MAX.to_le_bytes());
            }
            server
                .handle(&input[..input_len], buffer)
                .map_err(|_| EINVAL)
        });
        client.negotiate().unwrap();
        assert_eq!(client.attach(1, b"root", b""), Err(EPERM));
        let (root, _) = client.attach(0, b"root", b"").unwrap();
        let Walk::Complete { fid: null, .. } = client.walk(root, &[b"null"]).unwrap() else {
            panic!("missing null device")
        };
        let null_open = client.open(null, crate::O_RDWR | crate::O_APPEND).unwrap();
        assert_eq!(client.write(null_open, 100, b"discard"), Ok(7));
        assert_eq!(client.read(null_open, 100, &mut [0]), Ok(0));
        client.clunk(null).unwrap();
        let Walk::Complete { fid: control, .. } = client.walk(root, &[b"hgcctl"]).unwrap() else {
            panic!("missing display control")
        };
        assert_eq!(client.open(control, O_RDONLY), Err(EACCES));
        let control_open = client.open(control, O_WRONLY).unwrap();
        assert_eq!(client.write(control_open, 0, &[0, 1]), Err(EINVAL));
        assert!(enabled.get());
        assert_eq!(client.write(control_open, 0, &[0]), Ok(1));
        assert!(!enabled.get());
        assert_eq!(client.write(control_open, 1, &[1]), Ok(1));
        assert!(enabled.get());
        let fid = walk(&mut client, root);
        assert_eq!(client.open(fid, O_RDONLY), Err(EACCES));
        assert_eq!(
            client.write(control_open, 2, &[HgcControl::Text as u8]),
            Ok(1)
        );
        assert_eq!(client.open(fid, O_WRONLY), Err(EBUSY));
        assert_eq!(
            client.write(control_open, 3, &[HgcControl::Graphics as u8]),
            Ok(1)
        );
        let writer = client.open(fid, O_WRONLY).unwrap();
        assert_eq!(
            client.write(control_open, 4, &[HgcControl::Text as u8]),
            Err(EBUSY)
        );
        assert_eq!(
            client.write(control_open, 4, &[HgcControl::Graphics as u8]),
            Err(EBUSY)
        );
        client.clunk(control).unwrap();
        let second = walk(&mut client, root);
        assert_eq!(client.open(second, O_WRONLY), Err(EBUSY));
        assert_eq!(client.read(writer, 0, &mut [0]), Err(EBADF));
        assert_eq!(client.write(writer, 1, &[4]), Err(EINVAL));

        invalid_count.set(true);
        assert_eq!(client.write(writer, 0, &[9]), Err(EINVAL));
        let data = [0x81; MSIZE];
        let mut offset = 0;
        while offset < HGC_FRAME_BYTES - 1 {
            let remaining = HGC_FRAME_BYTES - 1 - offset;
            offset += client
                .write(writer, offset as u64, &data[..remaining.min(MSIZE)])
                .unwrap();
        }
        assert_eq!(visible.get(), (0, 0));
        // This write would straddle frames. Only the final byte is consumed.
        assert_eq!(client.write(writer, offset as u64, &[0x25, 0x42]), Ok(1));
        assert_eq!(visible.get(), (0x81, 0x25));
        assert_eq!(client.write(writer, HGC_FRAME_BYTES as u64, &[0x42]), Ok(1));
        assert_eq!(visible.get(), (0x81, 0x25));
        client.clunk(fid).unwrap();
        assert_eq!(client.write(writer, 0, &[1]), Err(EBADF));

        let writer = client.open(second, O_WRONLY).unwrap();
        assert_eq!(client.write(writer, 0, &[0x92]), Ok(1));
        // A new protocol version also clunks all open fids.
        client.negotiate().unwrap();
        assert_eq!(visible.get(), (0x81, 0x25));
        let (root, _) = client.attach(0, b"root", b"").unwrap();
        let last = walk(&mut client, root);
        let writer = client.open(last, O_WRONLY).unwrap();
        assert_eq!(client.write(writer, 0, &[0x21]), Ok(1));
    }
}
