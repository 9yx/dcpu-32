#![no_std]
#![no_main]

use core::{ffi::c_void, hint::black_box, ptr};

unsafe extern "C" {
    fn memcpy(to: *mut c_void, from: *const c_void, count: usize) -> *mut c_void;
    fn __dcpu32_syscall(regs: *mut [u32; 6]);
    fn abort() -> !;
}

const WORDS: usize = 16384;
static SOURCE: [u32; WORDS] = [0x1234_abcd; WORDS];
static mut DEST: [u32; WORDS + 1] = [0; WORDS + 1];

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let dest = ptr::addr_of_mut!(DEST).cast::<u32>();
    unsafe {
        let copied = black_box(memcpy)(dest.cast(), SOURCE.as_ptr().cast(), size_of_val(&SOURCE));
        assert_eq!(copied, dest.cast());
        assert_eq!(dest.read_volatile(), SOURCE[0]);
        assert_eq!(dest.add(WORDS - 1).read_volatile(), SOURCE[WORDS - 1]);
        assert_eq!(dest.add(WORDS).read_volatile(), 0);
        __dcpu32_syscall(&mut [1, 0, u32::from(b'M'), 0, 0, 0]);
        __dcpu32_syscall(&mut [0; 6]);
        abort()
    }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    unsafe { abort() }
}
