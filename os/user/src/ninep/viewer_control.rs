use crate::{
    clipboard::{ClipboardOwner, ClipboardViewers, WM_CHANGECBCHAIN},
    session_messages::{SessionMessage, SessionMessages}, session_windows::SessionWindows,
    EBADF, EINVAL, EMFILE, ENOENT, EPERM,
};

pub const CLIPBOARD_VIEWER_PATH: &[u8] = b"/dev/userclipview";
pub const CLIPBOARD_VIEWER_BYTES: usize = 8;
pub const CLIPBOARD_VIEWER_SET_SYNC: u8 = 1;
pub const CLIPBOARD_VIEWER_SUCCESSOR: u8 = 2;
pub const CLIPBOARD_VIEWER_SET_REPLY_BYTES: usize = 16;

#[derive(Clone, Copy)]
enum Reply {
    Window(Option<ClipboardOwner>),
    Registration { previous: Option<ClipboardOwner>, owner: Option<u32> },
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
        events: &mut SessionMessages, owner: u32, stamp: impl FnOnce() -> Result<crate::session_messages::SessionMessageStamp, u32>,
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
        let reset = window == 0 && input[4..] == [CLIPBOARD_VIEWER_SET_SYNC];
        if !reset && !windows.owns(viewer.process, viewer.window) {
            return Err(ENOENT);
        }
        let response = match &input[4..] {
            [] => {
                let next = self.chain.add(viewer, || {
                    events.draw_clipboard(viewer, owner, stamp()?);
                    Ok(())
                })?;
                Reply::Window(next)
            }
            [CLIPBOARD_VIEWER_SET_SYNC] if reset => {
                let previous = self.chain.clear(|viewer| events.cancel_viewer_notifications(viewer.window));
                Reply::Registration { previous, owner: None }
            }
            [CLIPBOARD_VIEWER_SET_SYNC] => {
                let previous = self.chain.register(viewer, |repair| {
                    if let Some((predecessor, next)) = repair {
                        let stamp = stamp()?;
                        // The caller receives the new successor and a fresh draw in this call.
                        events.cancel_viewer_notifications(viewer.window);
                        events.change_viewer_link(predecessor, viewer.window, next, stamp);
                    }
                    Ok(())
                })?;
                Reply::Registration { previous, owner: Some(owner) }
            }
            [CLIPBOARD_VIEWER_SUCCESSOR] => Reply::Window(self.chain.successor(viewer)),
            &[a, b, c, d] => {
                let next = u32::from_le_bytes([a, b, c, d]);
                let removed = self.chain.remove(viewer, next, |_, head| {
                    if let Some(head) = head {
                        events.post(chain_change(head, viewer.window, next), stamp()?)?;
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
            Reply::Registration { previous, owner } => {
                let output = output.get_mut(..CLIPBOARD_VIEWER_SET_REPLY_BYTES).ok_or(EINVAL)?;
                output[..8].copy_from_slice(&window_bytes(previous));
                output[8..12].copy_from_slice(&u32::from(owner.is_some()).to_le_bytes());
                output[12..].copy_from_slice(&owner.unwrap_or(0).to_le_bytes());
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{session_messages::SessionMessageStamp, EAGAIN};

    #[test]
    fn authenticated_viewer_reset_returns_the_head_and_cancels_pending_notifications() {
        let mut windows = SessionWindows::new();
        let [first, second] = [7, 8].map(|process| {
            let window = windows.reserve(process).unwrap();
            windows.publish(window).unwrap();
            ClipboardOwner { process, window }
        });
        let mut control = ViewerControl::new();
        let mut events = SessionMessages::new();
        let stamp = SessionMessageStamp { time_us: 0, position: [0; 2] };
        let first_registration = control.open(7, &windows).unwrap();
        assert_eq!(control.write(first_registration, 0, &first.window.to_le_bytes(), &windows, &mut events, 42,
            || Ok(stamp)), Ok(4));
        let second_registration = control.open(8, &windows).unwrap();
        assert_eq!(control.write(second_registration, 0, &second.window.to_le_bytes(), &windows, &mut events, 42,
            || Ok(stamp)), Ok(4));
        assert!(events.pending_bytes(7) != 0 && events.pending_bytes(8) != 0);
        events.change_viewer_link(first, 90, 0, stamp);
        let promoted = control.open(7, &windows).unwrap();
        let [a, b, c, d] = first.window.to_le_bytes();
        assert_eq!(control.write(promoted, 0, &[a, b, c, d, CLIPBOARD_VIEWER_SET_SYNC],
            &windows, &mut events, 42, || Ok(stamp)), Ok(5));
        let mut reply = [0xff; CLIPBOARD_VIEWER_SET_REPLY_BYTES];
        assert_eq!(control.read(promoted, 5, &mut reply), Ok(reply.len()));
        assert_eq!(&reply[..8], &window_bytes(Some(second)));
        assert_eq!(events.take(7).err(), Some(EAGAIN));
        assert_eq!(events.take(8).unwrap().message.id, crate::clipboard::WM_DRAWCLIPBOARD);
        let repair = events.take(8).unwrap().message;
        assert_eq!((repair.id, repair.wparam, repair.lparam), (WM_CHANGECBCHAIN, first.window, 0));
        events.draw_clipboard(first, 42, stamp);
        events.draw_clipboard(second, 42, stamp);

        assert_eq!(control.open(9, &windows), Err(ENOENT));
        let reset = control.open(8, &windows).unwrap();
        assert_eq!(control.write(reset, 0, &[0; 4], &windows, &mut events, 42, || Ok(stamp)), Err(ENOENT));
        assert_eq!(control.write(reset, 0, &[0, 0, 0, 0, CLIPBOARD_VIEWER_SET_SYNC],
            &windows, &mut events, 42, || Ok(stamp)), Ok(5));
        assert_eq!(control.read(reset, 5, &mut reply), Ok(reply.len()));
        assert_eq!(&reply[..8], &window_bytes(Some(first)));
        assert_eq!(&reply[8..], &[0; 8]);
        assert_eq!(control.chain.head(), None);
        assert_eq!(events.take(7).err(), Some(EAGAIN));
        assert_eq!(events.take(8).err(), Some(EAGAIN));
    }
}
