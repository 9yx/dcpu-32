#![no_std]
#![no_main]

use dcpu32_os_abi::{IO_BUFFER_MAX, SERVER_PID};
use dcpu32_user::{
    copy_from_caller, copy_to_caller,
    ninep::{ChildLayers, FrameSink, GraphicsExport, Session, HGC_STRIDE, USER_CLIPBOARD_PAINT_MAX},
    receive, receive_event_until, reply, ServerEvent,
    time::monotonic_micros,
    EAGAIN, EIO, EPERM, GRAPHICS_PROCESS_RESET,
};

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

dcpu32_user::entry!(run);

#[path = "platform/virtio_media.rs"]
mod virtio_media;
#[path = "platform/virtio_gpu.rs"]
mod virtio_gpu;
static mut GPU: virtio_gpu::Driver = virtio_gpu::Driver::new();
const PM_PRESENT_DELAY_US: u64 = 1_000;

impl dcpu32_user::ninep::ColorScanout for virtio_gpu::Driver {
    fn supports_overlay_move(&self) -> bool {
        virtio_gpu::Driver::supports_overlay_move(self)
    }
    fn present(&mut self, layout: dcpu32_user::sysmem::Layout, rect: [u32; 4]) -> Result<(), u32> {
        virtio_gpu::Driver::present(self, layout, rect)
    }
    fn overlay(
        &mut self,
        plane: u32,
        source: Option<(&dcpu32_user::SharedRam, dcpu32_user::sysmem::Layout, u32)>,
        src: [u32; 4],
        dst: [i32; 2],
        size: [u32; 2],
        opacity: u8,
    ) -> Result<(), u32> {
        virtio_gpu::Driver::set_overlay(self, plane, source, src, dst, size, opacity)
    }
    fn move_overlay(&mut self, plane: u32, origin: [i32; 2]) -> Result<(), u32> {
        virtio_gpu::Driver::move_overlay(self, plane, origin)
    }
    fn release(&mut self) { virtio_gpu::Driver::release(self) }
}

const REGISTER_BASE: usize = 0xffff_4000;
const KEYBOARD_DATA: *const u32 = (REGISTER_BASE + 0x100) as *const u32;
const POINTER_WARP: *mut u32 = (REGISTER_BASE + 0x104) as *mut u32;
const POINTER_MANAGED: *mut u32 = (REGISTER_BASE + 0x108) as *mut u32;
const SPEAKER_BASE: usize = 0xffff_5000;
const PAGE_BASE: usize = 0xfffe_0000;
const PAGE_BYTES: usize = 0x8000;
const BANK_BYTES: usize = 0x2000;
const EINVAL: u32 = 22;
const GRAPHICS: u32 = 0x02;
const VIDEO: u32 = 0x08;
const INITIAL_MODE: u32 = GRAPHICS | VIDEO;
const BLINK: u32 = 0x20;
const PAGE_ONE: u32 = 0x80;
const PRINTER_DATA: usize = 0x3bc;
const PRINTER_STATUS: usize = 0x3bd;
const PRINTER_CONTROL: usize = 0x3be;
const SELECT_AND_RELEASE_INIT: u32 = 0x0c;
const STROBE: u32 = 1;
static mut PTY_EXPORT: dcpu32_user::ninep::PtyExport = dcpu32_user::ninep::PtyExport::new()
    .with_clock(|| dcpu32_user::time::clock_gettime(dcpu32_user::time::CLOCK_REALTIME));
static mut GPI_FONT_STORAGE: [u8; 512 * 1024] = [0; 512 * 1024];
static mut FONT_STORAGE: [u8; 256 * 1024] = [0; 256 * 1024];
static mut MESSAGE_STORAGE: [u8; 64 * 1024] = [0; 64 * 1024];
static mut CLIPBOARD_STORAGE: [u8; 64 * 1024] = [0; 64 * 1024];
static mut CLIPBOARD_STAGING: [u8; 64 * 1024] = [0; 64 * 1024];
static mut CHILD_LAYERS: ChildLayers = ChildLayers::new();
static mut CLIPBOARD_PAINT: [u8; USER_CLIPBOARD_PAINT_MAX] = [0; USER_CLIPBOARD_PAINT_MAX];
// The service entry point runs once and owns the session and its backing buffers.
// Constructing the session here keeps its state and builder temporaries off the guest stack.
static mut GRAPHICS_SESSION: Session<GraphicsExport<'static, Hercules>> = Session::with_device_capacity(
    GraphicsExport::new(Hercules { mode: INITIAL_MODE, dirty: None }, monotonic_micros)
        .with_timer_clock(monotonic_micros)
        .with_child_layers(unsafe { &mut *core::ptr::addr_of_mut!(CHILD_LAYERS) })
        .with_entropy(entropy::fill)
        .with_terminal_clock(|| dcpu32_user::time::clock_gettime(dcpu32_user::time::CLOCK_REALTIME))
        .with_ptys(unsafe { &mut *core::ptr::addr_of_mut!(PTY_EXPORT) })
        .with_gre_segments(dcpu32_user::SharedRam::allocate)
        .with_sysmem(dcpu32_user::SharedRam::allocate)
        .with_typed_ram(dcpu32_user::SharedRam::allocate_contiguous)
        .with_system_menu_trees(dcpu32_user::SharedRam::allocate)
        .with_fonts(unsafe { &mut *core::ptr::addr_of_mut!(FONT_STORAGE) })
        .with_gpi_fonts(unsafe { &mut *core::ptr::addr_of_mut!(GPI_FONT_STORAGE) })
        .with_registered_messages(unsafe { &mut *core::ptr::addr_of_mut!(MESSAGE_STORAGE) })
        .with_clipboard(
            unsafe { &mut *core::ptr::addr_of_mut!(CLIPBOARD_STORAGE) },
            unsafe { &mut *core::ptr::addr_of_mut!(CLIPBOARD_STAGING) },
        )
        .with_clipboard_paint_storage(unsafe { &mut *core::ptr::addr_of_mut!(CLIPBOARD_PAINT) })
        .with_parallel_port(send_parallel, reset_parallel)
        .with_pointer_output(move_pointer)
        .with_speaker(submit_speaker),
    IO_BUFFER_MAX as u32,
).with_local_page_grants();
// CDMAGDA.DRV mode tables at 1:017A and 1:0186, followed by start address 0.
const GRAPHICS_TIMING: [u8; 14] = [0x35, 0x2d, 0x2e, 7, 0x5b, 2, 0x57, 0x57, 2, 3, 0, 0, 0, 0];
const TEXT_TIMING: [u8; 14] = [
    0x61, 0x50, 0x52, 0x0f, 0x19, 6, 0x19, 0x19, 2, 0x0d, 0x0b, 0x0c, 0, 0,
];

struct Hercules {
    mode: u32,
    dirty: Option<[usize; 4]>,
}

impl Hercules {
    fn register_address(port: usize) -> *mut u32 {
        (REGISTER_BASE + 4 * (port - 0x3b0)) as *mut u32
    }

    fn register(port: usize, value: u32) {
        // This role alone receives the framebuffer and register mappings at boot.
        if Self::attached() { unsafe { Self::register_address(port).write_volatile(value) } }
    }

    fn attached() -> bool { unsafe { POINTER_WARP.read_volatile() != 0 } }

    fn row_address(page: usize, y: usize) -> usize {
        PAGE_BASE + page * PAGE_BYTES + (y % 4) * BANK_BYTES + (y / 4) * HGC_STRIDE
    }

    fn start() {
        Self::register(0x3bf, 3);
        Self::register(0x3b8, INITIAL_MODE & !VIDEO);
        Self::program_timing(GRAPHICS_TIMING);
        Self::register(0x3b8, INITIAL_MODE);
    }

    fn program_timing(timing: [u8; 14]) {
        for (index, value) in timing.into_iter().enumerate() {
            Self::register(0x3b4, index as u32);
            Self::register(0x3b5, u32::from(value));
        }
    }

    fn set_mode(&mut self, mode: u32) {
        Self::register(0x3b8, mode);
        self.mode = mode;
    }

    fn fill_page(page: usize, bytes: usize, word: u32) {
        if !Self::attached() { return; }
        let start = PAGE_BASE + page * PAGE_BYTES;
        for address in (start..start + bytes).step_by(4) {
            unsafe { (address as *mut u32).write_volatile(word) };
        }
    }
}

fn wait_parallel_ready() -> Result<(), u32> {
    if !Hercules::attached() { return Err(dcpu32_user::ENODEV); }
    for _ in 0..512 {
        let status = unsafe { Hercules::register_address(PRINTER_STATUS).read_volatile() };
        // Check error, select and paper. Readiness also requires released ACK.
        if status & 0x38 != 0x18 {
            return Err(EIO);
        }
        if status & 0xc0 == 0xc0 {
            return Ok(());
        }
    }
    Err(EIO)
}

fn reset_parallel() {
    Hercules::register(PRINTER_CONTROL, SELECT_AND_RELEASE_INIT & !4);
    Hercules::register(PRINTER_CONTROL, SELECT_AND_RELEASE_INIT);
}

fn send_parallel(bytes: &[u8]) -> Result<usize, u32> {
    if bytes.is_empty() {
        return Ok(0);
    }
    Hercules::register(PRINTER_CONTROL, SELECT_AND_RELEASE_INIT);
    wait_parallel_ready()?;
    for (index, &byte) in bytes.iter().enumerate() {
        Hercules::register(PRINTER_DATA, u32::from(byte));
        Hercules::register(PRINTER_CONTROL, SELECT_AND_RELEASE_INIT | STROBE);
        Hercules::register(PRINTER_CONTROL, SELECT_AND_RELEASE_INIT);
        if wait_parallel_ready().is_err() {
            // The byte has crossed the hardware latch. A retry starts at the suffix.
            return Ok(index + 1);
        }
    }
    Ok(bytes.len())
}

impl FrameSink for Hercules {
    fn take_output_damage(&mut self) -> Option<[usize; 4]> {
        self.dirty.take()
    }

    fn mouse_present(&self) -> bool {
        unsafe { POINTER_WARP.read_volatile() != 0 }
    }

    fn set_pointer_managed(&mut self, managed: bool) {
        if Self::attached() { unsafe { POINTER_MANAGED.write_volatile(u32::from(managed)) } }
    }

    fn stage(&mut self, mut offset: usize, mut input: &[u8]) {
        if !Self::attached() { return; }
        let back_page = usize::from(self.mode & PAGE_ONE == 0);
        while !input.is_empty() {
            let row = offset / HGC_STRIDE;
            let x = offset % HGC_STRIDE;
            let count = (HGC_STRIDE - x).min(input.len());
            let address = Self::row_address(back_page, row) + x;
            for (index, &byte) in input[..count].iter().enumerate() {
                unsafe { ((address + index) as *mut u8).write_volatile(byte) };
            }
            offset += count;
            input = &input[count..];
        }
    }

    fn read_visible_row(&self, y: usize, row: &mut [u8; HGC_STRIDE]) {
        self.read_visible_span(y, 0, row);
    }

    fn read_visible_span(&self, y: usize, start: usize, bytes: &mut [u8]) {
        if !self.graphics_mode() { bytes.fill(0); return; }
        let page = usize::from(self.mode & PAGE_ONE != 0);
        let address = Self::row_address(page, y) + start;
        for (index, byte) in bytes.iter_mut().enumerate() {
            *byte = unsafe { ((address + index) as *const u8).read_volatile() };
        }
    }

    fn write_visible_row(&mut self, y: usize, row: &[u8; HGC_STRIDE]) {
        self.write_visible_span(y, 0, row);
    }

    fn write_visible_span(&mut self, y: usize, start: usize, bytes: &[u8]) {
        if bytes.is_empty() || !Self::attached() { return; }
        let end = start + bytes.len();
        self.dirty = Some(self.dirty.map_or([start, y, end, y + 1], |[x0, y0, x1, y1]| {
            [x0.min(start), y0.min(y), x1.max(end), y1.max(y + 1)]
        }));
        let page = usize::from(self.mode & PAGE_ONE != 0);
        let address = Self::row_address(page, y) + start;
        for (index, &byte) in bytes.iter().enumerate() {
            unsafe { ((address + index) as *mut u8).write_volatile(byte) };
        }
    }

    fn present(&mut self) {
        self.set_mode(self.mode ^ PAGE_ONE);
        self.dirty = Some([0, 0, HGC_STRIDE, dcpu32_user::ninep::HGC_HEIGHT]);
    }

    fn set_output_enabled(&mut self, enabled: bool) {
        self.set_mode((self.mode & !VIDEO) | if enabled { VIDEO } else { 0 });
    }

    fn graphics_mode(&self) -> bool {
        Self::attached() && self.mode & GRAPHICS != 0
    }

    fn set_graphics_mode(&mut self, graphics: bool) {
        if graphics {
            self.set_mode(GRAPHICS | PAGE_ONE);
            Self::program_timing(GRAPHICS_TIMING);
            Self::fill_page(1, PAGE_BYTES, 0x5555_5555);
        } else {
            self.set_mode(BLINK);
            Self::program_timing(TEXT_TIMING);
            Self::fill_page(1, 0x4000, 0x0720_0720);
            Self::fill_page(0, 80 * 25 * 2, 0x0720_0720);
        }
        self.set_output_enabled(true);
    }
}

fn submit_speaker(first: u32, second: u32) -> Result<(), u32> {
    let staging = SPEAKER_BASE as *mut u32;
    let command = (SPEAKER_BASE + 4) as *mut u32;
    // The image maps the speaker registers exclusively in this service.
    unsafe {
        if staging.read_volatile() == 0 {
            return Err(EAGAIN);
        }
        staging.write_volatile(first);
        command.write_volatile(second);
    }
    Ok(())
}

fn move_pointer(x: u16, y: u16) {
    // The graphics role owns the register page and validates the screen position.
    unsafe { POINTER_WARP.write_volatile(u32::from(x) | (u32::from(y) << 16)) }
}

#[path = "platform/entropy.rs"]
mod entropy;

fn run() -> i32 {
    if Hercules::attached() { Hercules::start(); }
    let session = unsafe { &mut *core::ptr::addr_of_mut!(GRAPHICS_SESSION) };
    if virtio_media::initialize_input().is_ok() { session.export_mut().attach_input(virtio_media::read_input); }
    if virtio_media::initialize_audio().is_ok() { session.export_mut().attach_audio(virtio_media::write_audio); }
    if unsafe { (dcpu32_os_abi::vm::GPU_MMIO as *const u32).read_volatile() } == 0x7472_6976 {
        let gpu = unsafe { &mut *core::ptr::addr_of_mut!(GPU) };
        session.export_mut().attach_color(gpu, |bytes| dcpu32_user::SharedRam::allocate_dma(
            dcpu32_user::sysmem::GPU_FRAME_ADDRESS, bytes));
    }
    // The single service loop owns these buffers. Keep the stack available for
    // nested 9P requests that calculate window geometry.
    static mut INPUT: [u8; IO_BUFFER_MAX] = [0; IO_BUFFER_MAX];
    static mut OUTPUT: [u8; IO_BUFFER_MAX] = [0; IO_BUFFER_MAX];
    let input = unsafe { &mut *core::ptr::addr_of_mut!(INPUT) };
    let output = unsafe { &mut *core::ptr::addr_of_mut!(OUTPUT) };
    let mut present_at = None;
    loop {
        let cursor_at = session.export_mut().pm_cursor_deadline();
        let deadline = cursor_at.into_iter().chain(present_at).min();
        let event = match deadline {
            Some(deadline) => receive_event_until(false, Some(deadline)),
            None => receive().map(|(caller, request)| ServerEvent::Call(caller, request)),
        };
        let Some(event) = event else { break; };
        if matches!(event, ServerEvent::Deadline) && present_at == deadline && cursor_at != deadline {
            present_at = None;
            let _ = session.export_mut().present_pm_color();
            continue;
        }
        session.export_mut().erase_pm_cursor_overlay();
        let ServerEvent::Call(caller, [request, origin, _, capacity]) = event else {
            session.export_mut().compose_pm_cursor_overlay();
            present_at = None;
            let _ = session.export_mut().present_pm_color();
            continue;
        };
        let request = request as usize;
        let capacity = capacity as usize;
        let mut present_now = false;
        let result = if caller != SERVER_PID {
            Err(EPERM)
        } else if !(1..=capacity).contains(&request) || capacity > IO_BUFFER_MAX {
            Err(EINVAL)
        } else {
            let input = &mut input[..request];
            copy_from_caller(caller, input)
                .and_then(|()| {
                    if origin & GRAPHICS_PROCESS_RESET != 0 {
                        let process = origin & !GRAPHICS_PROCESS_RESET;
                        if input != [0] || process == 0 {
                            return Err(EINVAL);
                        }
                        present_now = true;
                        session.export_mut().reset_process(process);
                        output[0] = 0;
                        return Ok(1);
                    }
                    if origin == 0 && input == [0] {
                        present_now = true;
                        loop {
                            let word = unsafe { KEYBOARD_DATA.read_volatile() };
                            if word == 0 {
                                break;
                            }
                            let export = session.export_mut();
                            let result = if word & (1 << 31) != 0 {
                                export.enqueue_hardware_pointer(
                                    (word & 0x3ff) as u16,
                                    ((word >> 10) & 0x1ff) as u16,
                                    ((word >> 19) & 7) as u8,
                                    ((word >> 22) & 7) as u8,
                                )
                            } else {
                                let [virtual_key, scan, modifiers, _] = word.to_le_bytes().map(u32::from);
                                export.enqueue_hardware_key(virtual_key, scan, modifiers)
                            };
                            // Physical devices cannot retry an edge. Drain the level IRQ.
                            match result {
                                Ok(()) | Err(EAGAIN) => (),
                                Err(error) => return Err(error),
                            }
                        }
                        output[0] = 0;
                        return Ok(1);
                    }
                    session
                        .handle_for_process(input, &mut output[..capacity], origin)
                        .map_err(|_| EINVAL)
                })
                .and_then(|size| copy_to_caller(caller, &output[..size]).map(|()| size as u32))
        };
        let graphics = session.export_mut();
        graphics.compose_pm_cursor_overlay();
        if present_now || !graphics.can_defer_pm_color() {
            present_at = None;
            let _ = graphics.present_pm_color();
        } else {
            match monotonic_micros() {
                Ok(now) if present_at.is_none_or(|at| now < at) => {
                    present_at.get_or_insert(now.saturating_add(PM_PRESENT_DELAY_US));
                }
                // Backend receive can prioritize queued calls over the deadline.
                _ => {
                    present_at = None;
                    let _ = graphics.present_pm_color();
                }
            }
        }
        let words = match result {
            Ok(size) => [0, size, 0, 0],
            Err(errno) => [errno, 0, 0, 0],
        };
        if !reply(caller, words) {
            return 1;
        }
    }
    0
}
