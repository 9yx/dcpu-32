extern crate alloc;

use alloc::vec::Vec;
use dcpu32_gpi::{Gpi, GpiError};
use dcpu32_win_user::{pmwin::{RectTracking, Thread, TrackInfo, HWND_DESKTOP, MSGF_TRACK, TF_SETPOINTERPOS,
    TF_VALIDATETRACKRECT, WM_CHAR, WM_QUIT}, Point};

use super::{desktop_result, dispatch_message, map_window_points, query_pointer_pos, queue_descriptor,
    session_window, set_pointer_pos};
use super::super::{post, read_record, receive, wire, write_record};

const WM_MOUSEMOVE: u32 = 0x70;
const BUTTON_RELEASES: [u32; 3] = [0x72, 0x75, 0x78];
const KEYUP: u32 = 0x40;
const VIRTUAL_KEY: u32 = 2;

pub(crate) extern "C" fn show_track_rect(hwnd: u32, show: u32) -> u32 {
    let request = wire::window_relation(wire::SHOW_TRACK_RECT, session_window(hwnd), u32::from(show != 0));
    desktop_result(&request).unwrap_or_default()
}

pub(crate) extern "C" fn track_rect(
    thread: &mut Thread<'_>, hwnd: u32, ps: Option<&Gpi<'_>>, info: Option<&mut TrackInfo>,
) -> u32 {
    let Some(info) = info else { return 0; };
    let Some(tracking) = RectTracking::new(*info, Point::new(8, 7)) else {
        thread.record_error(0x0008_1019, &[c"WinTrackRect received invalid tracking options or limits."]);
        return 0;
    };
    let (Some((queue, fd)), Some(origin)) = (queue_descriptor(thread), map_point(thread, hwnd, HWND_DESKTOP, Point::new(0, 0))) else {
        thread.record_error(0x0008_1001, &[c"WinTrackRect received an invalid window."]);
        return 0;
    };
    info.track = tracking.rectangle(Point::new(0, 0));
    if info.flags & TF_VALIDATETRACKRECT != 0 { return 1; }

    let Some(begin) = begin_record(session_window(hwnd), ps, tracking.border) else { return 0; };
    if write_record(fd, &begin).is_err() { return 0; }
    let Some(release) = read_record(fd).map(u32::from_le_bytes) else {
        let _ = write_record(fd, &wire::select(0, 0, wire::END_TRACK_RECT));
        return 0;
    };
    let anchor = thread.anchor();
    let mut quit = None;
    let accepted = (|| {
        if info.flags & TF_SETPOINTERPOS != 0 {
            warp(thread, offset(tracking.anchor(info.track), origin, i32::saturating_add))?;
        }
        let mut initial = Point::new(0, 0);
        if query_pointer_pos(thread, HWND_DESKTOP, Some(&mut initial)) == 0 { return None; }
        let mut pointer = initial;
        paint_frame(fd, info.track)?;
        loop {
            let mut message = receive(thread, anchor, 0, 0, 0, wire::GET, true, None)?;
            if !matches!(message.id, WM_QUIT) && message.id != u32::from(wire::CANCEL_TRACK_RECT_MESSAGE)
                && thread.call_message_filters(&mut message, MSGF_TRACK)
            {
                continue;
            }
            match message.id {
                WM_QUIT => {
                    quit = Some(message);
                    return Some(false);
                }
                id if id == u32::from(wire::CANCEL_TRACK_RECT_MESSAGE) => return Some(false),
                id if BUTTON_RELEASES.contains(&id) && (release == 0 || release == id) => {
                    info.track = tracking.rectangle(offset(Point::new(message.x, message.y), initial, i32::saturating_sub));
                    return Some(true);
                }
                WM_MOUSEMOVE => pointer = Point::new(message.x, message.y),
                WM_CHAR if message.param1 & (KEYUP | VIRTUAL_KEY) == VIRTUAL_KEY => {
                    let step = tracking.keyboard;
                    let delta = match message.param2 >> 16 {
                        0x08 => return Some(true),
                        0x0f => return Some(false),
                        0x15 => Point::new(-step.x, 0),
                        0x16 => Point::new(0, step.y),
                        0x17 => Point::new(step.x, 0),
                        0x18 => Point::new(0, -step.y),
                        _ => continue,
                    };
                    warp(thread, offset(pointer, delta, i32::saturating_add))?;
                    if query_pointer_pos(thread, HWND_DESKTOP, Some(&mut pointer)) == 0 { return None; }
                }
                WM_CHAR | 0x71..=0x79 => continue,
                _ => {
                    dispatch_message(thread, anchor, Some(&message));
                    if queue_descriptor(thread) != Some((queue, fd))
                        || map_point(thread, hwnd, HWND_DESKTOP, Point::new(0, 0)).is_none() {
                        return None;
                    }
                    continue;
                }
            }
            let next = tracking.rectangle(offset(pointer, initial, i32::saturating_sub));
            if next != info.track {
                paint_frame(fd, next)?;
                info.track = next;
            }
        }
    })();
    if queue_descriptor(thread) != Some((queue, fd)) { return 0; }
    let ended = write_record(fd, &wire::select(0, 0, wire::END_TRACK_RECT)).is_ok();
    if let Some(message) = quit {
        let stamp = dcpu32_win_user::pmwin::PostStamp { time: message.time, x: message.x, y: message.y };
        post(thread, queue, WM_QUIT as u16, message.param1, message.param2, &stamp);
    }
    u32::from(ended && accepted == Some(true))
}

fn offset(point: Point, delta: Point, combine: fn(i32, i32) -> i32) -> Point {
    Point::new(combine(point.x, delta.x), combine(point.y, delta.y))
}

fn map_point(thread: &Thread<'_>, from: u32, to: u32, mut point: Point) -> Option<Point> {
    (unsafe { map_window_points(thread, from, to, &mut point, 1) } != 0).then_some(point)
}

fn warp(thread: &Thread<'_>, point: Point) -> Option<()> {
    let coordinate = |value: i32| value.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
    (set_pointer_pos(thread, HWND_DESKTOP, coordinate(point.x), coordinate(point.y)) != 0).then_some(())
}

fn begin_record(hwnd: u32, ps: Option<&Gpi<'_>>, border: Point) -> Option<Vec<u8>> {
    let hps = match ps {
        Some(ps) => ps.raster_window()?,
        None => 0,
    };
    let mut record = Vec::new();
    record.try_reserve_exact(wire::TRACK_RECT_HEADER_BYTES).ok()?;
    for word in [hwnd, wire::BEGIN_TRACK_RECT, hps, border.x as u32, border.y as u32] {
        record.extend_from_slice(&word.to_le_bytes());
    }
    if let Some(ps) = ps {
        ps.visit_device_clip(|rect| {
            record.try_reserve(16).map_err(|_| GpiError::CAPACITY)?;
            for coordinate in [rect.left, rect.bottom, rect.right, rect.top] {
                record.extend_from_slice(&coordinate.to_le_bytes());
            }
            Ok(())
        }).ok()?;
    }
    Some(record)
}

fn paint_frame(fd: i32, rect: dcpu32_win_user::pmwin::RectL) -> Option<()> {
    let mut record = [0; wire::TRACK_RECT_UPDATE_BYTES];
    for (field, word) in record.as_chunks_mut::<4>().0.iter_mut().zip([
        0, wire::UPDATE_TRACK_RECT, rect.left as u32, rect.bottom as u32, rect.right as u32, rect.top as u32,
    ]) {
        *field = word.to_le_bytes();
    }
    write_record(fd, &record).ok()
}
