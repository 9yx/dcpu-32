//! Video buffer collection layout and the local 9P client contract.

use crate::EINVAL;

pub const CONTROL: &[u8] = b"/dev/sysmem";
pub const SCANOUT_CONTROL: &[u8] = b"/dev/sysmem-hgc";
pub const BUFFERS: &[u8] = b"/dev/sysmem-buffers";
pub const MONO1: u32 = 1;
pub const XRGB8888: u32 = 2;
pub const NV12: u32 = 4;
pub const HGC_SCANOUT: u32 = 1;
pub const GPU_SCANOUT: u32 = 2;
pub const GPU_CONTROL: &[u8] = b"/dev/sysmem-gpu";
pub const GPU_WIDTH: u32 = 2560;
pub const GPU_HEIGHT: u32 = 1440;
pub const GPU_FRAME_ADDRESS: u32 = dcpu32_os_abi::vm::GPU_FRAME_START;
pub const GPU_MAX_BYTES: u32 = dcpu32_os_abi::vm::GPU_DMA_END - GPU_FRAME_ADDRESS;
pub(crate) const PRESENT_RECT: u8 = 4;

pub const MAX_COLLECTION_BYTES: u32 = 8 * 1024 * 1024;
pub(crate) const CREATE: u8 = 1;
pub(crate) const PRESENT: u8 = 2;
#[cfg(feature = "graphics")]
pub(crate) const PRESENT_LAYER: u8 = 3;
pub(crate) const CREATE_BYTES: usize = 37;
pub(crate) const INFO_BYTES: usize = 36;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Constraints {
    pub width: (u32, u32),
    pub height: (u32, u32),
    pub count: (u32, u32),
    pub formats: u32,
    pub row_alignment: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Layout {
    pub format: u32,
    pub width: u32,
    pub height: u32,
    pub count: u32,
    pub stride: u32,
    pub frame_bytes: u32,
    pub buffer_pitch: u32,
    pub bytes: u32,
}

fn align(value: u32, alignment: u32) -> Option<u32> {
    value.checked_add(alignment - 1).map(|value| value & !(alignment - 1))
}

impl Constraints {
    pub const fn exact(format: u32, width: u32, height: u32, count: u32) -> Self {
        Self { width: (width, width), height: (height, height), count: (count, count),
            formats: format, row_alignment: 1 }
    }

    /// Intersect participant constraints and choose a deterministic linear layout.
    pub fn negotiate(self, other: Self) -> Result<Layout, u32> {
        self.negotiate_limit(other, MAX_COLLECTION_BYTES)
    }

    pub(crate) fn negotiate_limit(self, other: Self, max_bytes: u32) -> Result<Layout, u32> {
        fn bounded(a: (u32, u32), b: (u32, u32), limit: u32) -> Option<(u32, u32)> {
            let low = a.0.max(b.0);
            let high = a.1.min(b.1).min(limit);
            (a.0 != 0 && b.0 != 0 && low <= high).then_some((low, high))
        }
        let (width, max_width) = bounded(self.width, other.width, 4096).ok_or(EINVAL)?;
        let (height, max_height) = bounded(self.height, other.height, 4096).ok_or(EINVAL)?;
        let (count, _) = bounded(self.count, other.count, 8).ok_or(EINVAL)?;
        if !self.row_alignment.is_power_of_two() || !other.row_alignment.is_power_of_two() {
            return Err(EINVAL);
        }
        let alignment = self.row_alignment.max(other.row_alignment);
        if alignment > 4096 {
            return Err(EINVAL);
        }
        let formats = self.formats & other.formats;
        for format in [MONO1, XRGB8888, NV12] {
            if formats & format == 0 {
                continue;
            }
            let (width, height) = if format == NV12 { ((width + 1) & !1, (height + 1) & !1) }
                else { (width, height) };
            if width > max_width || height > max_height {
                continue;
            }
            let row = match format {
                MONO1 => width.div_ceil(8),
                XRGB8888 => width * 4,
                _ => width,
            };
            let stride = align(row, alignment).ok_or(EINVAL)?;
            let scanlines = if format == NV12 { height + height / 2 } else { height };
            let frame_bytes = stride.checked_mul(scanlines).ok_or(EINVAL)?;
            let buffer_pitch = align(frame_bytes, 4096).ok_or(EINVAL)?;
            let bytes = buffer_pitch.checked_mul(count).ok_or(EINVAL)?;
            if bytes <= max_bytes {
                return Ok(Layout { format, width, height, count, stride, frame_bytes, buffer_pitch, bytes });
            }
        }
        Err(EINVAL)
    }
}

pub(crate) fn words<const N: usize>(bytes: &[u8]) -> Result<[u32; N], u32> {
    if bytes.len() != N * 4 {
        return Err(EINVAL);
    }
    let mut result = [0; N];
    for (out, field) in result.iter_mut().zip(bytes.chunks_exact(4)) {
        *out = u32::from_le_bytes(field.try_into().unwrap());
    }
    Ok(result)
}

pub(crate) fn encode(bytes: &mut [u8], words: &[u32]) {
    for (field, word) in bytes.chunks_exact_mut(4).zip(words) {
        field.copy_from_slice(&word.to_le_bytes());
    }
}

#[cfg(target_arch = "dcpu32")]
mod client {
    use super::*;
    use crate::{EBADF, EIO, O_CLOEXEC, O_RDWR, close, open, read, vm, write};

    struct Fd(i32);

    impl Drop for Fd {
        fn drop(&mut self) { let _ = close(self.0); }
    }

    pub struct Collection {
        control: Fd,
        mapping: *mut u8,
        layout: Layout,
    }

    impl Collection {
        pub fn create(constraints: Constraints, usage: u32) -> Result<Self, u32> {
            let path = match usage { HGC_SCANOUT => SCANOUT_CONTROL, GPU_SCANOUT => GPU_CONTROL, 0 => CONTROL, _ => return Err(EINVAL) };
            let control = Fd(open(path, O_RDWR | O_CLOEXEC)?);
            let mut request = [0; CREATE_BYTES];
            request[0] = CREATE;
            encode(&mut request[1..], &[usage, constraints.width.0, constraints.width.1,
                constraints.height.0, constraints.height.1, constraints.count.0, constraints.count.1,
                constraints.formats, constraints.row_alignment]);
            if write(control.0, &request)? != request.len() {
                return Err(EIO);
            }
            let mut response = [0; INFO_BYTES];
            let mut received = 0;
            while received < response.len() {
                let count = read(control.0, &mut response[received..])?;
                if count == 0 { return Err(EIO); }
                received += count;
            }
            let [id, format, width, height, count, stride, frame_bytes, buffer_pitch, bytes] = words(&response)?;
            let layout = Layout { format, width, height, count, stride, frame_bytes, buffer_pitch, bytes };
            if id == 0 || count == 0 || frame_bytes > buffer_pitch || buffer_pitch % 4096 != 0
                || buffer_pitch.checked_mul(count) != Some(bytes) || !(1..=if usage == GPU_SCANOUT { GPU_MAX_BYTES } else { MAX_COLLECTION_BYTES }).contains(&bytes) {
                return Err(EIO);
            }
            let mut path = [0; BUFFERS.len() + 11];
            path[..BUFFERS.len()].copy_from_slice(BUFFERS);
            path[BUFFERS.len()] = b'/';
            let mut suffix = [0; 10];
            let mut at = suffix.len();
            let mut id = id;
            while id != 0 {
                at -= 1;
                suffix[at] = b'0' + (id % 10) as u8;
                id /= 10;
            }
            let start = BUFFERS.len() + 1;
            let end = start + suffix.len() - at;
            path[start..end].copy_from_slice(&suffix[at..]);
            let pixels = Fd(open(&path[..end], O_RDWR | O_CLOEXEC)?);
            let mapping = unsafe {
                vm::mmap(core::ptr::null_mut(), bytes as usize, vm::PROT_READ | vm::PROT_WRITE,
                    vm::MAP_SHARED, pixels.0, 0)
            }?;
            Ok(Self { control, mapping, layout })
        }

        pub fn layout(&self) -> Layout { self.layout }

        /// Copy into the selected buffer's visible byte range. Presentation is synchronous.
        pub fn write(&mut self, index: u32, bytes: &[u8]) -> Result<(), u32> {
            if bytes.len() != self.layout.frame_bytes as usize {
                return Err(EINVAL);
            }
            self.write_range(index, 0, bytes)
        }

        /// Update a region inside a single buffer, including an individual video plane.
        pub fn write_range(&mut self, index: u32, start: usize, bytes: &[u8]) -> Result<(), u32> {
            let size = self.layout.frame_bytes as usize;
            if index >= self.layout.count || start > size || bytes.len() > size - start {
                return Err(EINVAL);
            }
            let offset = index as usize * self.layout.buffer_pitch as usize + start;
            // Avoid manufacturing a uniquely borrowed Rust slice over shared pages.
            let head = bytes.len().min(offset.wrapping_neg() & 3);
            let (prefix, rest) = bytes.split_at(head);
            for (at, &byte) in prefix.iter().enumerate() {
                unsafe { self.mapping.add(offset + at).write_volatile(byte) };
            }
            let offset = offset + head;
            let (words, tail) = rest.as_chunks::<4>();
            for (at, word) in words.iter().enumerate() {
                unsafe { self.mapping.add(offset + at * 4).cast::<u32>()
                    .write_volatile(u32::from_le_bytes(*word)) };
            }
            for (at, &byte) in tail.iter().enumerate() {
                unsafe { self.mapping.add(offset + words.len() * 4 + at).write_volatile(byte) };
            }
            Ok(())
        }

        pub fn present(&self, index: u32) -> Result<(), u32> {
            if index >= self.layout.count { return Err(EBADF); }
            let mut packet = [0; 5];
            packet[0] = PRESENT;
            encode(&mut packet[1..], &[index]);
            if write(self.control.0, &packet)? != packet.len() { return Err(EIO); }
            Ok(())
        }

        /// Transfer and display a changed GPU rectangle, in physical pixels.
        pub fn present_rect(&self, index: u32, x: u32, y: u32, width: u32, height: u32) -> Result<(), u32> {
            if index >= self.layout.count { return Err(EBADF); }
            let mut packet = [0; 21];
            packet[0] = PRESENT_RECT;
            encode(&mut packet[1..], &[index, x, y, width, height]);
            if write(self.control.0, &packet)? != packet.len() { return Err(EIO); }
            Ok(())
        }

        /// Publish an opaque or masked USER layer from this collection.
        #[cfg(feature = "graphics")]
        pub fn present_layer(&self, header: &[u8]) -> Result<(), u32> {
            let mut packet = [0; 1 + crate::ninep::USER_CHILD_LAYER_MASKED_HEADER_BYTES];
            let payload = packet.get_mut(1..1 + header.len()).ok_or(EINVAL)?;
            payload.copy_from_slice(header);
            packet[0] = PRESENT_LAYER;
            let length = 1 + header.len();
            if write(self.control.0, &packet[..length])? != length { return Err(EIO); }
            Ok(())
        }
    }

    impl Drop for Collection {
        fn drop(&mut self) {
            let _ = unsafe { vm::munmap(self.mapping, self.layout.bytes as usize) };
        }
    }
}

#[cfg(target_arch = "dcpu32")]
pub use client::Collection;
