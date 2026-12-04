#![no_std]
#![no_main]

use dcpu32_os_abi::{IO_BUFFER_MAX, SERVER_PID};
use dcpu32_user::{
    copy_from_caller, copy_to_caller,
    ninep::{FrameSink, GraphicsExport, Session, HGC_STRIDE},
    receive, reply,
    time::monotonic_micros,
    EIO, EPERM, GRAPHICS_PROCESS_RESET,
};

dcpu32_user::entry!(run);

const REGISTER_BASE: usize = 0xffff_4000;
const PAGE_BASE: usize = 0xfffe_0000;
const PAGE_BYTES: usize = 0x8000;
const BANK_BYTES: usize = 0x2000;
const EINVAL: u32 = 22;
const GRAPHICS: u32 = 0x02;
const VIDEO: u32 = 0x08;
const BLINK: u32 = 0x20;
const PAGE_ONE: u32 = 0x80;
const PRINTER_DATA: usize = 0x3bc;
const PRINTER_STATUS: usize = 0x3bd;
const PRINTER_CONTROL: usize = 0x3be;
const SELECT_AND_RELEASE_INIT: u32 = 0x0c;
const STROBE: u32 = 1;
static mut PTY_EXPORT: dcpu32_user::ninep::PtyExport = dcpu32_user::ninep::PtyExport::new()
    .with_clock(|| dcpu32_user::time::clock_gettime(dcpu32_user::time::CLOCK_REALTIME));
static mut FONT_STORAGE: [u8; 256 * 1024] = [0; 256 * 1024];
static mut MESSAGE_STORAGE: [u8; 64 * 1024] = [0; 64 * 1024];
static mut CLIPBOARD_STORAGE: [u8; 64 * 1024] = [0; 64 * 1024];
static mut CLIPBOARD_STAGING: [u8; 64 * 1024] = [0; 64 * 1024];
// CDMAGDA.DRV mode tables at 1:017A and 1:0186, followed by start address 0.
const GRAPHICS_TIMING: [u8; 14] = [0x35, 0x2d, 0x2e, 7, 0x5b, 2, 0x57, 0x57, 2, 3, 0, 0, 0, 0];
const TEXT_TIMING: [u8; 14] = [
    0x61, 0x50, 0x52, 0x0f, 0x19, 6, 0x19, 0x19, 2, 0x0d, 0x0b, 0x0c, 0, 0,
];

struct Hercules {
    mode: u32,
}

impl Hercules {
    fn register_address(port: usize) -> *mut u32 {
        (REGISTER_BASE + 4 * (port - 0x3b0)) as *mut u32
    }

    fn register(port: usize, value: u32) {
        // This role alone receives the framebuffer and register mappings at boot.
        unsafe { Self::register_address(port).write_volatile(value) }
    }

    fn start() -> Self {
        Self::register(0x3bf, 3);
        let mut display = Self { mode: 0 };
        display.set_mode(GRAPHICS);
        Self::program_timing(GRAPHICS_TIMING);
        display.set_output_enabled(true);
        display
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
        let start = PAGE_BASE + page * PAGE_BYTES;
        for address in (start..start + bytes).step_by(4) {
            unsafe { (address as *mut u32).write_volatile(word) };
        }
    }
}

fn wait_parallel_ready() -> Result<(), u32> {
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
    fn stage(&mut self, mut offset: usize, mut input: &[u8]) {
        let back_page = usize::from(self.mode & PAGE_ONE == 0);
        let page = PAGE_BASE + back_page * PAGE_BYTES;
        while !input.is_empty() {
            let row = offset / HGC_STRIDE;
            let x = offset % HGC_STRIDE;
            let count = (HGC_STRIDE - x).min(input.len());
            let address = page + (row % 4) * BANK_BYTES + (row / 4) * HGC_STRIDE + x;
            for (index, &byte) in input[..count].iter().enumerate() {
                unsafe { ((address + index) as *mut u8).write_volatile(byte) };
            }
            offset += count;
            input = &input[count..];
        }
    }

    fn present(&mut self) {
        self.set_mode(self.mode ^ PAGE_ONE);
    }

    fn set_output_enabled(&mut self, enabled: bool) {
        self.set_mode((self.mode & !VIDEO) | if enabled { VIDEO } else { 0 });
    }

    fn graphics_mode(&self) -> bool {
        self.mode & GRAPHICS != 0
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

#[path = "platform/entropy.rs"]
mod entropy;

fn run() -> i32 {
    // The graphics service runs once per session and owns this storage.
    let fonts = unsafe { &mut *core::ptr::addr_of_mut!(FONT_STORAGE) };
    let messages = unsafe { &mut *core::ptr::addr_of_mut!(MESSAGE_STORAGE) };
    let clipboard = unsafe { &mut *core::ptr::addr_of_mut!(CLIPBOARD_STORAGE) };
    let staging = unsafe { &mut *core::ptr::addr_of_mut!(CLIPBOARD_STAGING) };
    let export = GraphicsExport::new(Hercules::start(), || {
        monotonic_micros().map(|micros| (micros / 1_000) as u32)
    })
        .with_entropy(entropy::fill)
        .with_terminal_clock(|| dcpu32_user::time::clock_gettime(dcpu32_user::time::CLOCK_REALTIME))
        .with_ptys(unsafe { &mut *core::ptr::addr_of_mut!(PTY_EXPORT) })
        .with_fonts(fonts)
        .with_registered_messages(messages)
        .with_clipboard(clipboard, staging)
        .with_parallel_port(send_parallel);
    let mut session = Session::new(export, IO_BUFFER_MAX as u32);
    let mut input = [0; IO_BUFFER_MAX];
    let mut output = [0; IO_BUFFER_MAX];
    while let Some((caller, [request, origin, _, capacity])) = receive() {
        let request = request as usize;
        let capacity = capacity as usize;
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
                        session.export_mut().reset_process(process);
                        output[0] = 0;
                        return Ok(1);
                    }
                    session
                        .handle_for_process(input, &mut output[..capacity], origin)
                        .map_err(|_| EINVAL)
                })
                .and_then(|size| copy_to_caller(caller, &output[..size]).map(|()| size as u32))
        };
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
