use dcpu32_user::{
    close, ninep::{ClipboardCommand, CLIPBOARD_EMPTY_START, CLIPBOARD_EMPTY_FINISH}, open, poll::{poll, PollFd, POLLIN}, read,
    EAGAIN, EINTR, EIO, O_CLOEXEC, O_RDWR,
};
use dcpu32_gpi::{bitmap::Bitmap, metafile::Metafile};
use dcpu32_win_user::pmwin::{
    ClipboardBuffer, ClipboardInput, ClipboardOutput, QueueLease, Thread, CFI_HANDLE, CFI_OWNERFREE,
};

use super::{await_send, dispatch_sent, owner, queue_reply, window::{queue_descriptor, session_window}, wire, write_record};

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
    let mut lease = QueueLease { handle: 0, descriptor, owner, close: |_, fd| close(fd) };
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
    let [a, b, c, d] = lease.handle.to_le_bytes();
    let call = open(wire::SEND_PATH, O_RDWR | O_CLOEXEC).ok();
    let armed = call.is_some_and(|fd| write_record(fd, &[a, b, c, d, wire::CLIPBOARD_CLOSE_ARM]).is_ok());
    let closed = write_record(lease.descriptor, &[ClipboardCommand::ClosePm as u8]).is_ok();
    if let Some(fd) = call {
        if armed && closed {
            let queue = queue_descriptor(thread);
            let _ = await_send(thread, queue, fd);
        }
        let _ = close(fd);
    }
    u32::from(closed)
}

fn query_format(thread: &Thread<'_>, command: ClipboardCommand, format: u16) -> Option<u16> {
    let request = request(command, u32::from(format));
    let value = if let Some(fd) = owner().and_then(|owner| thread.clipboard_descriptor(owner)) {
        queue_reply(fd, &request)
    } else {
        let fd = open(wire::CLIPBOARD_PATH, O_RDWR | O_CLOEXEC).ok()?;
        let value = queue_reply(fd, &request);
        let _ = close(fd);
        value
    }?;
    u16::try_from(value).ok()
}

pub(super) extern "C" fn enum_formats(thread: &Thread<'_>, _anchor: u32, last: u16) -> u16 {
    query_format(thread, ClipboardCommand::Next, last).unwrap_or_default()
}

pub(super) extern "C" fn query_format_info(
    thread: &Thread<'_>, _anchor: u32, format: u16, flags: Option<&mut u16>,
) -> u32 {
    let Some(info) = query_format(thread, ClipboardCommand::PmFormatInfo, format) else { return 0; };
    if let Some(flags) = flags { *flags = info; }
    1
}

fn upload_data(fd: i32, data: &[u8]) -> Result<(), u32> {
    let mut record = [0; 1025];
    record[0] = ClipboardCommand::UploadPm as u8;
    for chunk in data.chunks(1024) {
        record[1..=chunk.len()].copy_from_slice(chunk);
        write_record(fd, &record[..1 + chunk.len()])?;
    }
    Ok(())
}

fn bitmap_format(format: u16) -> bool { matches!(format, 2 | 4) }

fn metafile_format(format: u16) -> bool { matches!(format, 5 | 6) }

unsafe fn clipboard_buffer(buffer: ClipboardBuffer<'_>) -> Option<&mut [u8]> {
    if buffer.length == 0 { return Some(&mut []); }
    if buffer.bytes.is_null() || buffer.length > isize::MAX as usize { return None; }
    Some(unsafe { core::slice::from_raw_parts_mut(buffer.bytes, buffer.length) })
}

pub(super) unsafe extern "C" fn set_data(
    thread: &mut Thread<'_>, _anchor: u32, input: &mut ClipboardInput<'_, '_>, format: u16, flags: u16,
) -> u32 {
    let transfers = flags & CFI_OWNERFREE == 0;
    let result = match input {
        ClipboardInput::Deferred => set_packet(thread, None, format, flags),
        ClipboardInput::Bytes { bytes, length } if !bitmap_format(format) && !metafile_format(format) => {
            if *length > isize::MAX as usize || bytes.is_null() && *length != 0 { return 0; }
            let data = if *length == 0 { &[][..] } else { unsafe { core::slice::from_raw_parts(*bytes, *length) } };
            set_packet(thread, Some(data), format, flags)
        }
        ClipboardInput::Bitmap { handle, buffer } if bitmap_format(format) && flags & CFI_HANDLE != 0 => {
            let Some(bitmap) = handle.as_ref() else { return 0; };
            if buffer.bytes.is_null() || buffer.length > isize::MAX as usize { return 0; }
            let scratch = unsafe { core::slice::from_raw_parts_mut(buffer.bytes, buffer.length) };
            let Ok(packet) = bitmap.write_clipboard_bitmap(scratch) else { return 0; };
            let result = set_packet(thread, Some(packet), format, flags);
            if result.is_ok() && transfers { **handle = None; }
            result
        }
        ClipboardInput::Metafile(handle) if metafile_format(format) && flags & CFI_HANDLE != 0 => {
            let Some(metafile) = handle.as_ref() else { return 0; };
            let result = set_packet(thread, Some(metafile.bytes()), format, flags);
            if result.is_ok() && transfers { **handle = None; }
            result
        }
        _ => return 0,
    };
    u32::from(result.is_ok())
}

fn set_packet(thread: &mut Thread<'_>, data: Option<&[u8]>, format: u16, flags: u16) -> Result<(), u32> {
    let length = match data {
        Some(data) if data.len() < u32::MAX as usize => data.len() as u32,
        Some(_) => return Err(dcpu32_user::EOVERFLOW),
        None => u32::MAX,
    };
    let pack = |request: &mut [u8]| {
        request[..2].copy_from_slice(&format.to_le_bytes());
        request[2..4].copy_from_slice(&flags.to_le_bytes());
        request[4..].copy_from_slice(&length.to_le_bytes());
    };
    if let Some(window) = thread.clipboard_render_window(format) {
        let data = data.ok_or(dcpu32_user::EINVAL)?;
        let fd = open(wire::CLIPBOARD_PATH, O_RDWR | O_CLOEXEC)?;
        let mut request = [0; 13];
        request[0] = ClipboardCommand::RenderPm as u8;
        request[1..5].copy_from_slice(&session_window(window).to_le_bytes());
        pack(&mut request[5..]);
        let result = write_record(fd, &request).and_then(|()| upload_data(fd, data));
        return result.and(close(fd));
    }
    let fd = owner().and_then(|owner| thread.clipboard_descriptor(owner)).ok_or(dcpu32_user::EBADF)?;
    let mut request = [0; 9];
    request[0] = ClipboardCommand::SetPm as u8;
    pack(&mut request[1..]);
    write_record(fd, &request)?;
    let result = upload_data(fd, data.unwrap_or_default());
    if result.is_err() { let _ = write_record(fd, &[ClipboardCommand::CancelPm as u8]); }
    result
}

fn request_render(thread: &mut Thread<'_>, lease: u32, format: u16) -> Result<(), u32> {
    let mut request = [0; dcpu32_user::ninep::CLIPBOARD_RENDER_BYTES];
    request[..4].copy_from_slice(&lease.to_le_bytes());
    request[4..8].copy_from_slice(&u32::from(format).to_le_bytes());
    request[8] = dcpu32_user::ninep::CLIPBOARD_RENDER_REQUEST;
    let call = open(wire::SEND_PATH, O_RDWR | O_CLOEXEC)?;
    let result = write_record(call, &request).and_then(|()| await_send(thread, queue_descriptor(thread), call));
    let _ = close(call);
    result.map(|_| ())
}

pub(super) unsafe extern "C" fn query_data(
    thread: &mut Thread<'_>, _anchor: u32, format: u16, output: ClipboardOutput<'_, '_>,
) -> u32 {
    match output {
        ClipboardOutput::Size => query_packet(thread, format, &mut []),
        ClipboardOutput::Bytes(buffer) if !bitmap_format(format) && !metafile_format(format) => {
            let Some(bytes) = (unsafe { clipboard_buffer(buffer) }) else { return 0; };
            query_packet(thread, format, bytes)
        }
        ClipboardOutput::Bitmap { handle, buffer, colors } if bitmap_format(format) && handle.is_none() => {
            let Some(bytes) = (unsafe { clipboard_buffer(buffer) }) else { return 0; };
            let size = query_packet(thread, format, bytes);
            if size == 0 { return 0; }
            let Some(packet) = bytes.get_mut(..size as usize) else { return size; };
            let Ok(bitmap) = Bitmap::from_clipboard_bitmap(packet, colors) else { return 0; };
            *handle = Some(bitmap);
            size
        }
        ClipboardOutput::Metafile { handle, buffer } if metafile_format(format) && handle.is_none() => {
            let Some(bytes) = (unsafe { clipboard_buffer(buffer) }) else { return 0; };
            let size = query_packet(thread, format, bytes);
            if size == 0 { return 0; }
            let Some(packet) = bytes.get_mut(..size as usize) else { return size; };
            let Ok(metafile) = Metafile::load(packet) else { return 0; };
            *handle = Some(metafile);
            size
        }
        _ => 0,
    }
}

fn query_packet(thread: &mut Thread<'_>, format: u16, buffer: &mut [u8]) -> u32 {
    let Some(owner) = owner() else { return 0; };
    let Some(lease) = thread.clipboard_lease(owner) else { return 0; };
    let (fd, handle) = (lease.descriptor, lease.handle);
    let [low, high] = format.to_le_bytes();
    let command = [ClipboardCommand::GetPm as u8, low, high];
    match write_record(fd, &command) {
        Ok(()) => (),
        Err(EAGAIN) if request_render(thread, handle, format).is_ok()
            && thread.clipboard_lease(owner).is_some_and(|lease| (lease.descriptor, lease.handle) == (fd, handle)) =>
        {
            if write_record(fd, &command).is_err() { return 0; }
        }
        Err(_) => return 0,
    };
    let mut length = [0; 4];
    if read_bytes(fd, &mut length).is_err() { return 0; }
    let length = u32::from_le_bytes(length);
    if let Some(bytes) = buffer.get_mut(..length as usize) {
        if read_bytes(fd, bytes).is_err() { return 0; }
    }
    length
}

fn read_bytes(fd: i32, mut bytes: &mut [u8]) -> Result<(), u32> {
    while !bytes.is_empty() {
        match read(fd, bytes) {
            Ok(0) => return Err(EIO),
            Ok(count) => bytes = &mut bytes[count..],
            Err(EINTR) => (),
            Err(error) => return Err(error),
        }
    }
    Ok(())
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

pub(super) extern "C" fn set_viewer(thread: &mut Thread<'_>, _anchor: u32, hwnd: u32) -> u32 {
    let queue = queue_descriptor(thread);
    let source = queue.map_or(0, |(handle, _)| handle);
    let request = wire::window_relation(wire::SET_CLIPBOARD_VIEWER, session_window(hwnd), source);
    let Ok(call) = open(wire::SEND_PATH, O_RDWR | O_CLOEXEC) else { return 0; };
    let result = write_record(call, &request).and_then(|()| await_send(thread, queue, call));
    let _ = close(call);
    u32::from(result.is_ok())
}
