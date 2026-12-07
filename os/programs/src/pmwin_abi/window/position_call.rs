//! Typed position data returned by the owning window's message queue.

extern crate alloc;

use alloc::vec::Vec;
use dcpu32_user::{close, open, O_CLOEXEC, O_RDWR};
use dcpu32_win_user::pmwin::{Thread, WindowPos};

use super::{collect_saved_positions, frame::owner::transport, prepare_position, query_placement,
    queue_descriptor, PreparedPosition};
use crate::pmwin_abi::{await_send_record, wire, write_record};

pub(super) fn prepare(thread: &mut Thread<'_>, request: WindowPos, root: u32) -> Option<PreparedPosition> {
    let queue = queue_descriptor(thread)?;
    let fd = open(wire::SEND_PATH, O_RDWR | O_CLOEXEC).ok()?;
    let input = transport::position_request(queue.0, request.window, wire::PREPARE_WINDOW_POSITION, root,
        [request, WindowPos::default()]);
    let result = write_record(fd, &input).ok().and_then(|_| {
        let reply = await_send_record::<{wire::SEND_RESULT_BYTES + wire::PREPARED_POSITION_BYTES}>(
            thread, Some(queue), fd).ok()?;
        let (header, bytes) = reply.split_first_chunk::<{wire::SEND_RESULT_BYTES}>().unwrap();
        if header[4..] != 1u32.to_le_bytes() { return None; }
        let change = decode(bytes.try_into().ok()?)?;
        (change.position.window == request.window && change.previous.window == request.window).then_some(change)
    });
    let _ = close(fd);
    result
}

pub(in crate::pmwin_abi) fn reply_prepared(
    thread: &mut Thread<'_>, hwnd: u32, queue: (u32, i32), token: u32, mut request: WindowPos,
) {
    request.window = hwnd;
    let prepared = thread.with_sent_context(|thread| {
        query_placement(thread, hwnd).and_then(|previous| prepare_position(thread, &request, previous))
    });
    if queue_descriptor(thread) != Some(queue) { return; }
    let mut reply = [0; 12 + wire::PREPARED_POSITION_BYTES];
    reply[..12].copy_from_slice(&wire::window_relation(
        wire::REPLY_PREPARED_POSITION, u32::from(prepared.is_some()), token,
    ));
    if let Some(prepared) = prepared {
        reply[12..].copy_from_slice(&encode(prepared));
    }
    let _ = write_record(queue.1, &reply);
}

fn encode(change: PreparedPosition) -> [u8; wire::PREPARED_POSITION_BYTES] {
    let mut bytes = [0; wire::PREPARED_POSITION_BYTES];
    let (positions, fields) = bytes.split_at_mut(wire::WINDOW_POS_PAIR_BYTES);
    for (out, position) in positions.chunks_exact_mut(wire::WINDOW_POS_BYTES).zip([change.position, change.previous]) {
        out.copy_from_slice(&transport::encode(position));
    }
    let (metadata, copy) = fields.split_at_mut(20);
    let (mode, restore) = match change.frame {
        wire::PmFramePlacement::Unchanged => (0, [0; 4]),
        wire::PmFramePlacement::Maximize(restore) => (1, restore),
        wire::PmFramePlacement::Minimize(restore) => (2, restore),
        wire::PmFramePlacement::Restore => (3, [0; 4]),
    };
    metadata[..4].copy_from_slice(&change.changed.to_le_bytes());
    metadata[4..8].copy_from_slice(&change.style.to_le_bytes());
    metadata[8..12].copy_from_slice(&((mode << 1) | u32::from(change.redraw)).to_le_bytes());
    for (field, value) in metadata[12..].chunks_exact_mut(2).zip(restore) {
        field.copy_from_slice(&value.to_le_bytes());
    }
    copy.copy_from_slice(&change.copy.unwrap_or_default().fields());
    bytes
}

fn decode(bytes: &[u8; wire::PREPARED_POSITION_BYTES]) -> Option<PreparedPosition> {
    let (positions, fields) = bytes.split_first_chunk::<{wire::WINDOW_POS_PAIR_BYTES}>().unwrap();
    let [position, previous] = positions.as_chunks::<{wire::WINDOW_POS_BYTES}>().0 else { unreachable!() };
    let (metadata, copy) = fields.split_first_chunk::<20>().unwrap();
    let changed = u32::from_le_bytes(metadata[..4].try_into().unwrap());
    let style = u32::from_le_bytes(metadata[4..8].try_into().unwrap());
    let flags = u32::from_le_bytes(metadata[8..12].try_into().unwrap());
    let restore = core::array::from_fn(|i| i16::from_le_bytes(metadata[12..].as_chunks::<2>().0[i]));
    let frame = match flags >> 1 {
        0 => wire::PmFramePlacement::Unchanged,
        1 => wire::PmFramePlacement::Maximize(restore),
        2 => wire::PmFramePlacement::Minimize(restore),
        3 => wire::PmFramePlacement::Restore,
        _ => return None,
    };
    Some(PreparedPosition {
        position: transport::decode(position),
        previous: transport::decode(previous),
        changed,
        style,
        redraw: flags & 1 != 0,
        frame,
        scope: super::PositionScope::Local,
        copy: wire::PmResizeCopy::decode(copy.try_into().ok()?).ok()?,
    })
}

pub(super) fn collect(thread: &mut Thread<'_>, position: WindowPos, root: u32) -> Result<Option<Vec<WindowPos>>, ()> {
    let queue = queue_descriptor(thread).ok_or(())?;
    let fd = open(wire::SEND_PATH, O_RDWR | O_CLOEXEC).map_err(|_| ())?;
    let input = transport::position_request(queue.0, position.window, wire::COLLECT_WINDOW_POSITIONS, root,
        [position, WindowPos::default()]);
    let result = (|| {
        write_record(fd, &input).map_err(|_| ())?;
        let count = crate::pmwin_abi::await_send(thread, Some(queue), fd).map_err(|_| ())?;
        let count = usize::from(u16::try_from(count).map_err(|_| ())?);
        if count == 0 { return Ok(None); }
        let mut positions = Vec::new();
        positions.try_reserve_exact(count).map_err(|_| ())?;
        let mut chunk = [0; wire::SAVED_POSITION_CHUNK_BYTES];
        let length = count * wire::WINDOW_POS_BYTES;
        for offset in (0..length).step_by(chunk.len()) {
            let count = chunk.len().min(length - offset);
            let request = wire::window_text_request(wire::TAKE_SAVED_POSITIONS, offset as u32, 0, count as u32);
            super::read_text_chunk(fd, &request, &mut chunk[..count]).map_err(|_| ())?;
            positions.extend(chunk[..count].as_chunks::<{wire::WINDOW_POS_BYTES}>().0.iter().map(transport::decode));
        }
        Ok(Some(positions))
    })();
    let _ = close(fd);
    result
}

#[inline(never)]
pub(in crate::pmwin_abi) fn reply_saved(
    thread: &mut Thread<'_>, hwnd: u32, queue: (u32, i32), token: u32, mut position: WindowPos,
) {
    position.window = hwnd;
    let saved = thread.with_sent_context(|thread| collect_saved_positions(thread, position));
    if queue_descriptor(thread) != Some(queue) { return; }
    let count = match saved {
        Ok(Some(saved)) => upload_saved(queue.1, token, &saved).unwrap_or(u32::MAX),
        Ok(None) => 0,
        Err(()) => u32::MAX,
    };
    let _ = write_record(queue.1, &wire::window_relation(wire::REPLY_SAVED_POSITIONS, count, token));
}

fn upload_saved(fd: i32, token: u32, positions: &[WindowPos]) -> Option<u32> {
    let count = u32::from(u16::try_from(positions.len()).ok()?);
    if count == 0 { return Some(0); }
    write_record(fd, &wire::window_relation(wire::BEGIN_SAVED_POSITIONS, count, token)).ok()?;
    let mut buffer = [0; wire::TEXT_REQUEST_BYTES + wire::SAVED_POSITION_CHUNK_BYTES];
    for (index, chunk) in positions.chunks(wire::SAVED_POSITION_CHUNK_BYTES / wire::WINDOW_POS_BYTES).enumerate() {
        let (header, bytes) = buffer.split_at_mut(wire::TEXT_REQUEST_BYTES);
        let offset = index * wire::SAVED_POSITION_CHUNK_BYTES;
        let length = chunk.len() * wire::WINDOW_POS_BYTES;
        header.copy_from_slice(&wire::window_text_request(wire::WRITE_SAVED_POSITIONS,
            offset as u32, token, length as u32));
        for (out, position) in bytes.chunks_exact_mut(wire::WINDOW_POS_BYTES).zip(chunk) {
            out.copy_from_slice(&transport::encode(*position));
        }
        write_record(fd, &buffer[..wire::TEXT_REQUEST_BYTES + length]).ok()?;
    }
    Some(count)
}
