//! Open /dev/pmwindowdc/<HWND> with O_RDWR to hold one window device context.
//! /dev/pmwindowps/<HWND> uses the same stream protocol for independent cache
//! leases. A cached DC can coexist with the window DC and has no HWND lookup.
//!
//! Read the stream to get the current client size, client
//! origin, rectangle count and opaque native HDC as six little-endian words. Rectangles
//! are packed as four u16 edges in desktop coordinates with the y axis up.
//! Subtract the origin from each edge to recover window-local coordinates.
//!
//! Write a span header followed by its one-byte pels to draw a row. Write
//! a read header, then read the result, to sample a row. Coordinates are
//! window-local. On Hercules, pel indices are 0 and 1. Clipped pels read
//! as zero and ignore writes.

pub const PATH: &[u8] = b"/dev/pmwindowdc/";
pub const CACHE_PATH: &[u8] = b"/dev/pmwindowps/";
pub const GEOMETRY_HEADER_BYTES: usize = 24;

// Ordinary native DC storage is at least four-byte aligned.
pub const FIRST_HANDLE: core::num::NonZeroU32 = core::num::NonZeroU32::MIN;
pub const HANDLE_STEP: u32 = 4;
pub const CLIP_RECTANGLE_BYTES: usize = 8;
pub const GEOMETRY_BYTES: usize =
    GEOMETRY_HEADER_BYTES + CLIP_RECTANGLE_BYTES * dcpu32_gdi::Region::RECTANGLE_LIMIT;
const _: () = assert!(GEOMETRY_BYTES <= dcpu32_os_abi::IO_BUFFER_MAX - 24);


pub const SPAN_HEADER_BYTES: usize = 16;
pub const READ_SPAN: u32 = 1;
pub const WRITE_SPAN: u32 = 2;
pub const MAX_SPAN: usize = dcpu32_os_abi::IO_BUFFER_MAX - 24 - SPAN_HEADER_BYTES;

pub fn span_header(operation: u32, x: i32, y: i32, length: u32) -> [u8; SPAN_HEADER_BYTES] {
    let words = [operation, x as u32, y as u32, length];
    let mut bytes = [0; SPAN_HEADER_BYTES];
    for (field, word) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(words) {
        *field = word.to_le_bytes();
    }
    bytes
}
