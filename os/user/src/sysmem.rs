//! Video buffer collection layout and the local 9P client contract.

use crate::EINVAL;

pub const CONTROL: &[u8] = b"/dev/sysmem";
pub const SCANOUT_CONTROL: &[u8] = b"/dev/sysmem-hgc";
pub const BUFFERS: &[u8] = b"/dev/sysmem-buffers";
pub const MONO1: u32 = 1;
pub const XRGB8888: u32 = 2;
pub const NV12: u32 = 4;
/// Plain byte storage. Width is the visible byte count and height is one.
pub const BYTES: u32 = 8;
pub const HGC_SCANOUT: u32 = 1;
pub const GPU_SCANOUT: u32 = 2;
pub const GPU_CONTROL: &[u8] = b"/dev/sysmem-gpu";
pub const GPU_WIDTH: u32 = 2560;
pub const GPU_HEIGHT: u32 = 1440;
pub const GPU_FRAME_ADDRESS: u32 = dcpu32_os_abi::vm::GPU_FRAME_START;
pub const GPU_MAX_BYTES: u32 = dcpu32_os_abi::vm::GPU_DMA_END - GPU_FRAME_ADDRESS;
pub(crate) const PRESENT_RECT: u8 = 4;
pub(crate) const PRESENT_OVERLAY: u8 = 11;
pub(crate) const HIDE_OVERLAY: u8 = 12;
pub(crate) const MOVE_OVERLAY: u8 = 13;

pub const MAX_COLLECTION_BYTES: u32 = 8 * 1024 * 1024;
pub(crate) const CREATE: u8 = 1;
pub(crate) const PRESENT: u8 = 2;
#[cfg(feature = "graphics")]
pub(crate) const PRESENT_LAYER: u8 = 3;
pub(crate) const BEGIN: u8 = 5;
pub(crate) const INVITE: u8 = 6;
pub(crate) const JOIN: u8 = 7;
pub(crate) const ALLOCATE: u8 = 8;
pub(crate) const GET_INFO: u8 = 9;
pub(crate) const PLAY_PCM: u8 = 10;
pub const PCM_PERIOD_MAX: usize = 4096;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum Access {
    Read = 1,
    ReadWrite = 3,
}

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

    pub const fn bytes(min: u32, max: u32) -> Self {
        Self { width: (min, max), ..Self::exact(BYTES, 1, 1, 1) }
    }

    /// Retain the full feasible range until every participant has joined.
    pub fn intersect(self, other: Self) -> Result<Self, u32> {
        fn bounded(a: (u32, u32), b: (u32, u32)) -> Result<(u32, u32), u32> {
            let low = a.0.max(b.0);
            let high = a.1.min(b.1);
            if a.0 == 0 || b.0 == 0 || low > high { return Err(EINVAL); }
            Ok((low, high))
        }
        let formats = self.formats & other.formats & (MONO1 | XRGB8888 | NV12 | BYTES);
        let row_alignment = self.row_alignment.max(other.row_alignment);
        if formats == 0 || row_alignment > 4096 || !self.row_alignment.is_power_of_two()
            || !other.row_alignment.is_power_of_two() {
            return Err(EINVAL);
        }
        Ok(Self {
            width: bounded(self.width, other.width)?,
            height: bounded(self.height, other.height)?,
            count: bounded(self.count, other.count)?,
            formats, row_alignment,
        })
    }

    pub fn negotiate(self, other: Self) -> Result<Layout, u32> {
        self.negotiate_limit(other, MAX_COLLECTION_BYTES)
    }

    pub(crate) fn negotiate_limit(self, other: Self, max_bytes: u32) -> Result<Layout, u32> {
        let common = self.intersect(other)?;
        let count = common.count.0;
        if count > 8 { return Err(EINVAL); }
        for format in [MONO1, XRGB8888, NV12, BYTES] {
            if common.formats & format == 0 { continue; }
            let max_width = common.width.1.min(if format == BYTES { max_bytes } else { 4096 });
            let max_height = common.height.1.min(if format == BYTES { 1 } else { 4096 });
            let (width, height) = (common.width.0, common.height.0);
            if width > max_width || height > max_height { continue; }
            let (width, height) = if format == NV12 { ((width + 1) & !1, (height + 1) & !1) }
                else { (width, height) };
            if width > max_width || height > max_height { continue; }
            let row = match format {
                MONO1 => width.div_ceil(8),
                XRGB8888 => width * 4,
                _ => width,
            };
            let stride = align(row, common.row_alignment).ok_or(EINVAL)?;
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

fn constraints_words(c: Constraints) -> [u32; 8] {
    [c.width.0, c.width.1, c.height.0, c.height.1, c.count.0, c.count.1, c.formats, c.row_alignment]
}

pub(crate) fn buffer_path(mut id: u32, path: &mut [u8; BUFFERS.len() + 11]) -> usize {
    let mut start = path.len();
    while id != 0 {
        start -= 1;
        path[start] = b'0' + (id % 10) as u8;
        id /= 10;
    }
    start -= 1;
    path[start] = b'/';
    start -= BUFFERS.len();
    path[start..start + BUFFERS.len()].copy_from_slice(BUFFERS);
    start
}

pub(crate) fn create_request(constraints: Constraints, usage: u32) -> [u8; CREATE_BYTES] {
    let mut request = [0; CREATE_BYTES];
    request[0] = CREATE;
    encode(&mut request[1..5], &[usage]);
    encode(&mut request[5..], &constraints_words(constraints));
    request
}

pub(crate) fn decode_info(response: &[u8; INFO_BYTES], usage: u32) -> Result<(u32, Layout), u32> {
    let [id, format, width, height, count, stride, frame_bytes, buffer_pitch, bytes] = words(response)?;
    let layout = Layout { format, width, height, count, stride, frame_bytes, buffer_pitch, bytes };
    let limit = if usage == GPU_SCANOUT { GPU_MAX_BYTES } else { MAX_COLLECTION_BYTES };
    if id == 0 || count == 0 || frame_bytes > buffer_pitch || buffer_pitch % 4096 != 0
        || buffer_pitch.checked_mul(count) != Some(bytes) || !(1..=limit).contains(&bytes) {
        return Err(crate::EIO);
    }
    Ok((id, layout))
}

#[cfg(target_arch = "dcpu32")]
mod client {
    use super::*;
    use crate::{EACCES, EBADF, EIO, O_CLOEXEC, O_RDONLY, O_RDWR, close, open, read, vm, write};

    struct Fd(i32);

    impl Drop for Fd {
        fn drop(&mut self) { let _ = close(self.0); }
    }

    fn send(fd: &Fd, request: &[u8]) -> Result<(), u32> {
        if write(fd.0, request)? != request.len() { return Err(EIO); }
        Ok(())
    }

    fn receive<const N: usize>(fd: &Fd) -> Result<[u8; N], u32> {
        let mut bytes = [0; N];
        let mut at = 0;
        while at < N {
            let count = read(fd.0, &mut bytes[at..])?;
            if count == 0 { return Err(EIO); }
            at += count;
        }
        Ok(bytes)
    }

    fn buffer_fd(id: u32, access: Access) -> Result<i32, u32> {
        if id == 0 { return Err(EINVAL); }
        let mut path = [0; BUFFERS.len() + 11];
        let start = buffer_path(id, &mut path);
        let flags = match access { Access::Read => O_RDONLY, Access::ReadWrite => O_RDWR };
        open(&path[start..], flags | O_CLOEXEC)
    }

    /// A participant's independent control descriptor. A failed allocation or map can be retried.
    pub struct PendingCollection {
        control: Option<Fd>,
        id: u32,
    }

    impl PendingCollection {
        pub fn begin(constraints: Constraints) -> Result<Self, u32> {
            let control = Fd(open(CONTROL, O_RDWR | O_CLOEXEC)?);
            let mut request = [0; 33];
            request[0] = BEGIN;
            encode(&mut request[1..], &constraints_words(constraints));
            send(&control, &request)?;
            let id = u32::from_le_bytes(receive(&control)?);
            if id == 0 { return Err(EIO); }
            Ok(Self { control: Some(control), id })
        }

        pub fn id(&self) -> u32 { self.id }

        pub fn invite(&self, pid: u32, access: Access) -> Result<(), u32> {
            let mut request = [0; 9];
            request[0] = INVITE;
            encode(&mut request[1..], &[pid, access as u32]);
            send(self.fd()?, &request)
        }

        /// Join using the caller's authenticated process identity.
        pub fn join(id: u32, constraints: Constraints) -> Result<Self, u32> {
            let control = Fd(open(CONTROL, O_RDWR | O_CLOEXEC)?);
            let mut request = [0; 37];
            request[0] = JOIN;
            encode(&mut request[1..5], &[id]);
            encode(&mut request[5..], &constraints_words(constraints));
            send(&control, &request)?;
            Ok(Self { control: Some(control), id })
        }

        pub fn allocate(&self) -> Result<(), u32> { send(self.fd()?, &[ALLOCATE]) }

        /// Available to each joined participant after the creator successfully allocates.
        pub fn map(&mut self, access: Access) -> Result<Collection, u32> {
            let fd = self.fd()?;
            send(fd, &[GET_INFO])?;
            let (id, layout, mapping) = map_response(fd, 0, access)?;
            let control = self.control.take().expect("map requires an open participant");
            Ok(Collection { control, id, layout, mapping, access })
        }

        fn fd(&self) -> Result<&Fd, u32> { self.control.as_ref().ok_or(EBADF) }
    }

    fn map_response(control: &Fd, usage: u32, access: Access) -> Result<(u32, Layout, *mut u8), u32> {
        let response = receive::<INFO_BYTES>(control)?;
        let (id, layout) = decode_info(&response, usage)?;
        let bytes = layout.bytes;
        let pixels = Fd(buffer_fd(id, access)?);
        let protection = if access == Access::ReadWrite { vm::PROT_READ | vm::PROT_WRITE } else { vm::PROT_READ };
        let mapping = unsafe {
            vm::mmap(core::ptr::null_mut(), bytes as usize, protection, vm::MAP_SHARED, pixels.0, 0)
        }?;
        Ok((id, layout, mapping))
    }

    pub struct Collection {
        control: Fd,
        id: u32,
        mapping: *mut u8,
        layout: Layout,
        access: Access,
    }

    impl Collection {
        pub fn create(constraints: Constraints, usage: u32) -> Result<Self, u32> {
            Self::create_with_access(constraints, usage, Access::ReadWrite)
        }

        /// Allocate a collection and choose the protection of this mapping.
        pub fn create_with_access(constraints: Constraints, usage: u32, access: Access) -> Result<Self, u32> {
            let path = match usage { HGC_SCANOUT => SCANOUT_CONTROL, GPU_SCANOUT => GPU_CONTROL, 0 => CONTROL, _ => return Err(EINVAL) };
            let control = Fd(open(path, O_RDWR | O_CLOEXEC)?);
            let request = create_request(constraints, usage);
            send(&control, &request)?;
            let (id, layout, mapping) = map_response(&control, usage, access)?;
            Ok(Self { control, id, mapping, layout, access })
        }

        /// Open the participant's backing file for POSIX I/O. The caller owns the returned descriptor.
        pub fn open_buffer(&self, access: Access) -> Result<i32, u32> { buffer_fd(self.id, access) }

        /// Read bytes from the shared mapping, including updates from other processes.
        pub fn read_range(&self, index: u32, start: usize, bytes: &mut [u8]) -> Result<(), u32> {
            let offset = self.range_offset(index, start, bytes.len())?;
            unsafe { crate::shared_ram::read_mapped(self.mapping as usize + offset, bytes) };
            Ok(())
        }

        fn range_offset(&self, index: u32, start: usize, length: usize) -> Result<usize, u32> {
            let size = self.layout.frame_bytes as usize;
            if index >= self.layout.count || start > size || length > size - start { return Err(EINVAL); }
            Ok(index as usize * self.layout.buffer_pitch as usize + start)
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
            if self.access != Access::ReadWrite { return Err(EACCES); }
            let offset = self.range_offset(index, start, bytes.len())?;
            unsafe { crate::shared_ram::write_mapped(self.mapping as usize + offset, bytes) };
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

        /// Submit up to 4096 bytes of interleaved stereo S16LE at 48 kHz from a byte buffer.
        pub fn play_pcm(&self, index: u32, offset: u32, length: u32) -> Result<(), u32> {
            let mut packet = [0; 13];
            packet[0] = PLAY_PCM;
            encode(&mut packet[1..], &[index, offset, length]);
            send(&self.control, &packet)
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

        /// Show an XRGB8888 source buffer on hardware overlay `plane` (0..=3),
        /// scaled and positioned in physical pixels. `opacity` is global alpha.
        pub fn present_overlay(
            &self,
            plane: u32,
            source: &Collection,
            index: u32,
            src: [u32; 4],
            dst: [i32; 2],
            size: [u32; 2],
            opacity: u8,
        ) -> Result<(), u32> {
            let mut packet = [0; 1 + 12 * 4];
            packet[0] = PRESENT_OVERLAY;
            encode(&mut packet[1..], &[
                plane, source.id, index, src[0], src[1], src[2], src[3],
                dst[0] as u32, dst[1] as u32, size[0], size[1], u32::from(opacity),
            ]);
            send(&self.control, &packet)
        }

        /// Hide hardware overlay `plane` (0..=3).
        pub fn hide_overlay(&self, plane: u32) -> Result<(), u32> {
            let mut packet = [0; 5];
            packet[0] = HIDE_OVERLAY;
            encode(&mut packet[1..], &[plane]);
            send(&self.control, &packet)
        }

        /// Reposition a published hardware plane without reading its source again.
        pub fn move_overlay(&self, plane: u32, [x, y]: [i32; 2]) -> Result<(), u32> {
            let mut packet = [0; 13];
            packet[0] = MOVE_OVERLAY;
            encode(&mut packet[1..], &[plane, x as u32, y as u32]);
            send(&self.control, &packet)
        }
    }

    impl Drop for Collection {
        fn drop(&mut self) {
            let _ = unsafe { vm::munmap(self.mapping, self.layout.bytes as usize) };
        }
    }
}

#[cfg(target_arch = "dcpu32")]
pub use client::{Collection, PendingCollection};
