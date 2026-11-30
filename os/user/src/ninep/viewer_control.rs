use crate::{
    clipboard::{ClipboardOwner, ClipboardViewers, WM_CHANGECBCHAIN},
    session_messages::{SessionMessage, SessionMessages}, session_windows::SessionWindows,
    EBADF, EINVAL, EMFILE, ENOENT, EPERM,
};

pub const CLIPBOARD_VIEWER_PATH: &[u8] = b"/dev/userclipview";
pub const CLIPBOARD_VIEWER_BYTES: usize = 8;
pub const CLIPBOARD_VIEWER_SET_SYNC: u8 = 1;
pub const CLIPBOARD_VIEWER_SET_REPLY_BYTES: usize = 16;

#[derive(Clone, Copy)]
enum Reply {
    Window(Option<ClipboardOwner>),
    Registration { next: Option<ClipboardOwner>, owner_to_draw: Option<u32> },
}

#[derive(Clone, Copy)]
struct Request {
    process: u32,
    registration: u32,
    reply: Option<(u64, Reply)>,
}

pub(super) struct ViewerControl {
    pub(super) chain: ClipboardViewers,
    requests: [Option<Request>; 16],
}

impl ViewerControl {
    pub(super) const fn new() -> Self {
        Self { chain: ClipboardViewers::new(), requests: [None; 16] }
    }

    pub(super) fn open(&mut self, process: u32, windows: &SessionWindows) -> Result<u8, u32> {
        if process == 0 {
            return Err(EPERM);
        }
        let registration = windows.first_published(process).ok_or(ENOENT)?;
        let index = self.requests.iter().position(Option::is_none).ok_or(EMFILE)?;
        self.requests[index] = Some(Request { process, registration, reply: None });
        Ok(index as u8)
    }

    pub(super) fn close(&mut self, index: u8) {
        self.requests[usize::from(index)] = None;
    }

    pub(super) fn write(
        &mut self, index: u8, offset: u64, input: &[u8], windows: &SessionWindows,
        events: &mut SessionMessages, owner: u32, clock: fn() -> Result<u32, u32>,
    ) -> Result<usize, u32> {
        let request = self.requests[usize::from(index)].as_mut().ok_or(EBADF)?;
        if !windows.owns(request.process, request.registration) {
            return Err(EBADF);
        }
        if offset != 0 || request.reply.is_some() || input.len() < 4 {
            return Err(EINVAL);
        }
        let window = u32::from_le_bytes(input[..4].try_into().unwrap());
        let viewer = ClipboardOwner { process: request.process, window };
        if !windows.owns(viewer.process, viewer.window) {
            return Err(ENOENT);
        }
        let response = match &input[4..] {
            [] => {
                let (next, _) = self.chain.add(viewer, || {
                    events.draw_clipboard(viewer, owner, clock()?);
                    Ok(())
                })?;
                Reply::Window(next)
            }
            [CLIPBOARD_VIEWER_SET_SYNC] => {
                let (next, added) = self.chain.add(viewer, || Ok(()))?;
                Reply::Registration { next, owner_to_draw: added.then_some(owner) }
            }
            &[a, b, c, d] => {
                let next = u32::from_le_bytes([a, b, c, d]);
                let removed = self.chain.remove(viewer, next, |_, head| {
                    if let Some(head) = head {
                        events.post(chain_change(head, viewer.window, next), clock()?)?;
                    }
                    Ok(())
                })?;
                if removed {
                    events.cancel_viewer_notifications(viewer.window);
                }
                Reply::Window(removed.then_some(viewer))
            }
            _ => return Err(EINVAL),
        };
        request.reply = Some((input.len() as u64, response));
        Ok(input.len())
    }

    pub(super) fn read_head(&self, offset: u64, output: &mut [u8]) -> Result<usize, u32> {
        read_window(self.chain.head(), 0, offset, output)
    }

    pub(super) fn read(&self, index: u8, offset: u64, output: &mut [u8]) -> Result<usize, u32> {
        let request = self.requests[usize::from(index)].ok_or(EBADF)?;
        let (start, reply) = request.reply.ok_or(EINVAL)?;
        if offset != start {
            return Ok(0);
        }
        match reply {
            Reply::Window(viewer) => read_window(viewer, start, offset, output),
            Reply::Registration { next, owner_to_draw } => {
                let output = output.get_mut(..CLIPBOARD_VIEWER_SET_REPLY_BYTES).ok_or(EINVAL)?;
                output[..8].copy_from_slice(&window_bytes(next));
                output[8..12].copy_from_slice(&u32::from(owner_to_draw.is_some()).to_le_bytes());
                output[12..].copy_from_slice(&owner_to_draw.unwrap_or(0).to_le_bytes());
                Ok(output.len())
            }
        }
    }
}

pub(super) fn chain_change(head: ClipboardOwner, removed: u32, next: u32) -> SessionMessage {
    SessionMessage {
        process: head.process, window: head.window, id: WM_CHANGECBCHAIN, wparam: removed, lparam: next as i32,
    }
}

fn read_window(viewer: Option<ClipboardOwner>, start: u64, offset: u64, output: &mut [u8]) -> Result<usize, u32> {
    if offset != start {
        return Ok(0);
    }
    let output = output.get_mut(..CLIPBOARD_VIEWER_BYTES).ok_or(EINVAL)?;
    output.copy_from_slice(&window_bytes(viewer));
    Ok(output.len())
}

fn window_bytes(viewer: Option<ClipboardOwner>) -> [u8; CLIPBOARD_VIEWER_BYTES] {
    let (process, window) = viewer.map_or((0, 0), |viewer| (viewer.process, viewer.window));
    let mut output = [0; CLIPBOARD_VIEWER_BYTES];
    output[..4].copy_from_slice(&process.to_le_bytes());
    output[4..].copy_from_slice(&window.to_le_bytes());
    output
}
