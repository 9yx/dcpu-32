use dcpu32_user::{
    close, ninep::{ClipboardCommand, CLIPBOARD_EMPTY_START, CLIPBOARD_EMPTY_FINISH}, open, poll::{poll, PollFd, POLLIN}, read,
    EAGAIN, EINTR, EIO, O_CLOEXEC, O_RDWR,
};
use dcpu32_win_user::pmwin::{QueueLease, Thread};

use super::{await_send, dispatch_sent, owner, queue_reply, window::queue_descriptor, wire, write_record};

fn request(command: ClipboardCommand, value: u32) -> [u8; 5] {
    let [a, b, c, d] = value.to_le_bytes();
    [command as u8, a, b, c, d]
}

fn wait_open(thread: &mut Thread<'_>, fd: i32, opener: (u32, u32)) -> Result<Option<u32>, u32> {
    let mut lease = [0; 4];
    loop {
        if thread.clipboard_descriptor(opener).is_some() { return Ok(None); }
        match read(fd, &mut lease) {
            Ok(4) => return Ok(Some(u32::from_le_bytes(lease))),
            Err(EINTR) => continue,
            Err(EAGAIN) => (),
            Err(error) => return Err(error),
            _ => return Err(EIO),
        }
        let queue = queue_descriptor(thread);
        if let Some((_, queue_fd)) = queue {
            write_record(queue_fd, &wire::select(0, 0, wire::SENT_ONLY))?;
        }
        let mut fds = [
            PollFd { fd, events: POLLIN, revents: 0 },
            PollFd { fd: queue.map_or(-1, |(_, fd)| fd), events: POLLIN, revents: 0 },
        ];
        match poll(&mut fds, -1) {
            Err(EINTR) => continue,
            other => { other?; }
        }
        if fds[0].revents & POLLIN != 0 { continue; }
        let Some(queue) = queue.filter(|_| fds[1].revents & POLLIN != 0) else { return Err(EIO); };
        let mut bytes = [0; wire::SEND_BYTES];
        match read(queue.1, &mut bytes) {
            Ok(wire::SEND_BYTES) => dispatch_sent(thread, queue, &bytes),
            Err(EAGAIN | EINTR) => (),
            Err(error) => return Err(error),
            _ => return Err(EIO),
        }
    }
}

pub(super) extern "C" fn open_clipboard(thread: &mut Thread<'_>, _anchor: u32) -> u32 {
    let Some(owner) = owner() else { return 0; };
    if thread.clipboard_descriptor(owner).is_some() { return 1; }
    let Ok(descriptor) = open(wire::CLIPBOARD_PATH, O_RDWR | O_CLOEXEC) else { return 0; };
    let mut lease = QueueLease { handle: 0, descriptor, owner, close };
    if write_record(descriptor, &request(ClipboardCommand::OpenPm, owner.1)).is_err() {
        return 0;
    }
    match wait_open(thread, descriptor, owner) {
        Ok(Some(handle)) => {
            lease.handle = handle;
            thread.bind_clipboard(lease);
            1
        }
        Ok(None) => 1,
        Err(_) => 0,
    }
}

pub(super) extern "C" fn close_clipboard(thread: &mut Thread<'_>, _anchor: u32) -> u32 {
    let Some(lease) = owner().and_then(|owner| thread.take_clipboard(owner)) else { return 1; };
    u32::from(write_record(lease.descriptor, &[ClipboardCommand::ClosePm as u8]).is_ok())
}

pub(super) extern "C" fn enum_formats(thread: &Thread<'_>, _anchor: u32, last: u16) -> u16 {
    let Some(descriptor) = owner().and_then(|owner| thread.clipboard_descriptor(owner)) else { return 0; };
    queue_reply(descriptor, &request(ClipboardCommand::Next, u32::from(last)))
        .and_then(|format| u16::try_from(format).ok()).unwrap_or_default()
}

fn empty_with_lease(thread: &mut Thread<'_>, lease: u32) -> Result<(), u32> {
    let call = open(wire::SEND_PATH, O_RDWR | O_CLOEXEC)?;
    let [a, b, c, d] = lease.to_le_bytes();
    let queue = queue_descriptor(thread);
    let result = write_record(call, &[a, b, c, d, CLIPBOARD_EMPTY_START])
        .and_then(|()| match await_send(thread, queue, call) {
            // The owner window can disappear while the notification is in flight.
            Ok(_) | Err(dcpu32_user::ENOENT) => write_record(call, &[a, b, c, d, CLIPBOARD_EMPTY_FINISH]),
            Err(error) => Err(error),
        });
    let _ = close(call);
    result
}

pub(super) extern "C" fn empty_clipboard(thread: &mut Thread<'_>, anchor: u32) -> u32 {
    let Some(owner) = owner() else { return 0; };
    let temporary = thread.clipboard_lease(owner).is_none();
    if temporary && open_clipboard(thread, anchor) == 0 { return 0; }
    let Some(handle) = thread.clipboard_lease(owner).map(|lease| lease.handle) else { return 0; };
    let emptied = empty_with_lease(thread, handle).is_ok();
    let closed = !temporary || close_clipboard(thread, anchor) != 0;
    u32::from(emptied && closed)
}
