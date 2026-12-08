//! VirtIO-MMIO 2D driver for the graphics service. MMIO QueueNotify completes
//! synchronously on the DCPU board. One command is outstanding at a time.
use core::sync::atomic::{compiler_fence, Ordering};
use dcpu32_os_abi::vm::{GPU_DMA_END, GPU_DMA_START, GPU_FRAME_START, GPU_MMIO};
use dcpu32_user::{
    sysmem::{Layout, XRGB8888},
    SharedRam, EINVAL, EIO, ENODEV, EOPNOTSUPP,
};

const FRAME: u32 = GPU_FRAME_START;
const RESOURCE: u32 = 1;
// Overlay slots occupy resources 2..=5 with fixed increasing z order.
const OVERLAY_RESOURCE: u32 = 2;
const OVERLAY_SLOTS: u32 = 4;
const OVERLAY_MAX: u32 = 512;
const OVERLAY_STAGING: u32 = GPU_FRAME_START + 2560 * 1440 * 4;
const OVERLAY_STAGING_BYTES: u32 = 1024 * 1024;
// Feature selector 0, bit 23: the host implements the overlay plane command.
const OVERLAY_FEATURE: u32 = 1 << 23;
const MOVE_OVERLAY_FEATURE: u32 = 1 << 22;
const CREATE: u32 = 0x101;
const SET_SCANOUT: u32 = 0x103;
const FLUSH: u32 = 0x104;
const TRANSFER: u32 = 0x105;
const ATTACH: u32 = 0x106;
const DETACH: u32 = 0x107;
const UNREF: u32 = 0x102;
const SET_OVERLAY: u32 = 0x5000;
const MOVE_OVERLAY: u32 = 0x5001;
const OK: u32 = 0x1100;
const READY: u32 = 15; // ACKNOWLEDGE | DRIVER | FEATURES_OK | DRIVER_OK

// Two direct descriptors per queue. The cursor queue uses the same layout
// starting at byte 128. Pixel mappings never include this private page.
const DESCRIPTORS: usize = 0;
const AVAILABLE: usize = 32;
const USED: usize = 48;
const REQUEST: usize = 256;
const RESPONSE: usize = 512;

fn read(offset: u32) -> u32 {
    unsafe { ((GPU_MMIO + offset) as *const u32).read_volatile() }
}

fn write(offset: u32, value: u32) {
    unsafe { ((GPU_MMIO + offset) as *mut u32).write_volatile(value) }
}

// Safety: offsets below refer only to aligned fields within our mapped queue page.
fn put(page: *mut u8, offset: usize, value: u32) {
    unsafe { page.add(offset).cast::<u32>().write_volatile(value.to_le()) }
}

fn get(page: *mut u8, offset: usize) -> u32 {
    u32::from_le(unsafe { page.add(offset).cast::<u32>().read_volatile() })
}

fn put_half(page: *mut u8, offset: usize, value: u16) {
    unsafe { page.add(offset).cast::<u16>().write_volatile(value.to_le()) }
}

fn get_half(page: *mut u8, offset: usize) -> u16 {
    u16::from_le(unsafe { page.add(offset).cast::<u16>().read_volatile() })
}

pub struct Driver {
    queue_page: Option<SharedRam>,
    staging: Option<SharedRam>,
    submitted: u16,
    layout: Option<Layout>,
    overlay: u32,
}

impl Driver {
    pub const fn new() -> Self {
        Self {
            queue_page: None,
            staging: None,
            submitted: 0,
            layout: None,
            overlay: 0,
        }
    }

    fn initialize(&mut self, layout: Layout) -> Result<(), u32> {
        if read(0) != 0x7472_6976 || read(4) != 2 || read(8) != 16 {
            return Err(ENODEV);
        }
        if self.queue_page.is_none() {
            self.queue_page = Some(SharedRam::allocate_dma(GPU_DMA_START, 4096)?);
        }
        let page = self.queue_page.as_ref().ok_or(EIO)?.address();
        let result = self.configure(layout, page);
        if result.is_err() {
            // A failed SET_SCANOUT can follow a successful ATTACH. Revoke
            // every outstanding mapping before the collection is released.
            self.reset();
        }
        result
    }

    fn configure(&mut self, layout: Layout, page: *mut u8) -> Result<(), u32> {
        write(0x70, 0);
        if read(0x70) != 0 {
            return Err(EIO);
        }
        self.submitted = 0;
        for offset in (0..256).step_by(4) {
            put(page, offset, 0);
        }
        write(0x70, 1);
        write(0x70, 3);
        write(0x14, 1);
        if read(0x10) & 1 == 0 {
            return Err(ENODEV);
        }
        write(0x14, 0);
        let offered = read(0x10);
        let overlay = if offered & OVERLAY_FEATURE != 0 {
            offered & (OVERLAY_FEATURE | MOVE_OVERLAY_FEATURE)
        } else {
            0
        };
        for (selector, features) in [(0, overlay), (1, 1)] {
            write(0x24, selector);
            write(0x20, features);
        }
        write(0x70, 11);
        if read(0x70) != 11 {
            return Err(ENODEV);
        }
        self.overlay = overlay;
        for index in 0..2 {
            write(0x30, index);
            if read(0x34) < 2 {
                return Err(ENODEV);
            }
            write(0x38, 2);
            let base = GPU_DMA_START + 128 * index;
            for (reg, offset) in [(0x80, DESCRIPTORS), (0x90, AVAILABLE), (0xa0, USED)] {
                write(reg, base + offset as u32);
                write(reg + 4, 0);
            }
            put_half(page, 128 * index as usize + AVAILABLE, 1); // poll; no used-buffer IRQ
            write(0x44, 1);
        }
        write(0x70, READY);
        if read(0x70) != READY {
            return Err(EIO);
        }

        self.command(0x100, &[], 0x1101, 408)?;
        if get(page, RESPONSE + 40) == 0
            || get(page, RESPONSE + 32) < layout.width
            || get(page, RESPONSE + 36) < layout.height
        {
            return Err(EINVAL);
        }
        // B8G8R8X8_UNORM has exactly the guest XRGB8888 byte layout.
        self.command(
            CREATE,
            &[RESOURCE, 2, layout.stride / 4, layout.height],
            OK,
            24,
        )?;
        self.command(
            ATTACH,
            &[RESOURCE, 1, FRAME, 0, layout.frame_bytes, 0],
            OK,
            24,
        )?;
        self.command(
            SET_SCANOUT,
            &[0, 0, layout.width, layout.height, 0, RESOURCE],
            OK,
            24,
        )?;
        self.layout = Some(layout);
        Ok(())
    }

    fn command(&mut self, op: u32, body: &[u32], reply: u32, reply_len: u32) -> Result<(), u32> {
        let page = self.queue_page.as_ref().ok_or(EIO)?.address();
        put(page, REQUEST, op);
        for at in (4..24).step_by(4) {
            put(page, REQUEST + at, 0);
        }
        for (index, &value) in body.iter().enumerate() {
            put(page, REQUEST + 24 + index * 4, value);
        }

        put(page, DESCRIPTORS, GPU_DMA_START + REQUEST as u32);
        put(page, DESCRIPTORS + 4, 0);
        put(page, DESCRIPTORS + 8, 24 + 4 * body.len() as u32);
        put(page, DESCRIPTORS + 12, 0x0001_0001); // NEXT -> descriptor 1
        put(page, DESCRIPTORS + 16, GPU_DMA_START + RESPONSE as u32);
        put(page, DESCRIPTORS + 20, 0);
        put(page, DESCRIPTORS + 24, reply_len);
        put(page, DESCRIPTORS + 28, 2); // WRITE
        let slot = (self.submitted % 2) as usize;
        put_half(page, AVAILABLE + 4 + 2 * slot, 0);
        compiler_fence(Ordering::Release);
        self.submitted = self.submitted.wrapping_add(1);
        put_half(page, AVAILABLE + 2, self.submitted);
        compiler_fence(Ordering::SeqCst);
        write(0x50, 0);
        if get_half(page, USED + 2) != self.submitted {
            return Err(EIO);
        }
        compiler_fence(Ordering::Acquire);
        let entry = USED + 4 + 8 * slot;
        if get(page, entry) != 0
            || get(page, entry + 4) != reply_len
            || get(page, RESPONSE) != reply
        {
            return Err(EIO);
        }
        Ok(())
    }

    pub fn present(&mut self, layout: Layout, rect: [u32; 4]) -> Result<(), u32> {
        let [x, y, width, height] = rect;
        if layout.format != XRGB8888
            || layout.count != 1
            || layout.stride % 4 != 0
            || layout.width > layout.stride / 4
            || layout.stride.checked_mul(layout.height) != Some(layout.frame_bytes)
            || layout.frame_bytes > GPU_DMA_END - FRAME
            || width == 0
            || height == 0
            || x.checked_add(width)
                .is_none_or(|right| right > layout.width)
            || y.checked_add(height)
                .is_none_or(|bottom| bottom > layout.height)
        {
            return Err(EINVAL);
        }
        if self.layout != Some(layout) || read(0x70) != READY {
            self.layout = None;
            if let Err(error) = self.initialize(layout) {
                if error != ENODEV {
                    self.reset();
                }
                return Err(error);
            }
        }
        let offset = y * layout.stride + x * 4;
        let result = self
            .command(
                TRANSFER,
                &[x, y, width, height, offset, 0, RESOURCE, 0],
                OK,
                24,
            )
            .and_then(|()| self.command(FLUSH, &[x, y, width, height, RESOURCE, 0], OK, 24));
        if result.is_err() {
            self.reset();
        }
        result
    }

    /// Upload one XRGB8888 source rectangle into a plane and show it scaled.
    /// `source` is the visible frame of an ordinary sysmem buffer.
    pub fn set_overlay(
        &mut self,
        plane: u32,
        source: Option<(&SharedRam, Layout, u32)>,
        src: [u32; 4],
        dst: [i32; 2],
        size: [u32; 2],
        opacity: u8,
    ) -> Result<(), u32> {
        if self.overlay == 0 { return Err(EOPNOTSUPP); }
        if plane >= OVERLAY_SLOTS { return Err(EINVAL); }
        let Some((ram, layout, index)) = source else {
            return self.hide_overlay(plane);
        };
        let [x, y, width, height] = src;
        let [dst_x, dst_y] = dst;
        let [dst_w, dst_h] = size;
        if layout.format != XRGB8888
            || layout.count == 0
            || index >= layout.count
            || layout.stride % 4 != 0
            || layout.width > layout.stride / 4
            || layout.stride.checked_mul(layout.height) != Some(layout.frame_bytes)
            || width == 0
            || height == 0
            || width > OVERLAY_MAX
            || height > OVERLAY_MAX
            || x.checked_add(width).is_none_or(|right| right > layout.width)
            || y.checked_add(height).is_none_or(|bottom| bottom > layout.height)
            || dst_w == 0
            || dst_h == 0
        {
            return Err(EINVAL);
        }
        let offset = y * layout.stride + x * 4;
        let bytes = width * 4 * height;
        if bytes > OVERLAY_STAGING_BYTES {
            return Err(EINVAL);
        }
        if self.staging.is_none() {
            self.staging = Some(SharedRam::allocate_dma(OVERLAY_STAGING, OVERLAY_STAGING_BYTES as usize)?);
        }
        let staging = self.staging.as_ref().ok_or(EIO)?.address();
        // Only the overlay source is copied; the primary frame is never touched.
        let base = index * layout.buffer_pitch + offset;
        let mut pixels = [0; OVERLAY_MAX as usize * 4];
        let line = &mut pixels[..width as usize * 4];
        for row in 0..height as usize {
            ram.read(base as usize + row * layout.stride as usize, line);
            unsafe { core::ptr::copy_nonoverlapping(line.as_ptr(), staging.add(row * width as usize * 4), line.len()) };
        }
        let resource = OVERLAY_RESOURCE;
        self.command(CREATE, &[resource, 2, width, height], OK, 24)?;
        let result = (|| {
            self.command(ATTACH, &[resource, 1, OVERLAY_STAGING, 0, bytes, 0], OK, 24)?;
            self.command(TRANSFER, &[0, 0, width, height, 0, 0, resource, 0], OK, 24)?;
            self.command(
                SET_OVERLAY,
                &[
                    plane, resource, 0, 0, width, height,
                    dst_x as u32, dst_y as u32, dst_w, dst_h, u32::from(opacity),
                ],
                OK,
                24,
            )
        })();
        let cleanup = self.command(UNREF, &[resource, 0], OK, 24);
        if cleanup.is_err() {
            self.reset();
        }
        result.and(cleanup)
    }

    fn hide_overlay(&mut self, plane: u32) -> Result<(), u32> {
        self.command(SET_OVERLAY, &[plane, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], OK, 24)
    }

    pub fn supports_overlay_move(&self) -> bool {
        self.overlay & MOVE_OVERLAY_FEATURE != 0
    }

    pub fn move_overlay(&mut self, plane: u32, [x, y]: [i32; 2]) -> Result<(), u32> {
        if !self.supports_overlay_move() { return Err(EOPNOTSUPP); }
        if plane >= OVERLAY_SLOTS { return Err(EINVAL); }
        self.command(MOVE_OVERLAY, &[plane, x as u32, y as u32], OK, 24)
    }

    fn reset(&mut self) {
        write(0x70, 0);
        self.layout = None;
        self.overlay = 0;
    }

    pub fn release(&mut self) {
        // Detaching stops DMA before the service returns the memory to the next
        // client. The host resource remains scanned out until a new driver setup.
        if self.layout.take().is_some() {
            // Hide the overlays while the primary is still live, then revoke the
            // primary mapping. A failed hide still tears the device down.
            let mut hidden = true;
            if self.overlay != 0 {
                for plane in 0..OVERLAY_SLOTS {
                    if self.hide_overlay(plane).is_err() {
                        hidden = false;
                        break;
                    }
                }
            }
            if !hidden || self.command(DETACH, &[RESOURCE, 0], OK, 24).is_err() {
                self.reset();
            }
        }
    }
}
