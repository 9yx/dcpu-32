#![no_std]
#![no_main]

use core::{ffi::c_int, hint::black_box};

unsafe extern "C" {
    fn memcpy(dest: *mut u8, src: *const u8, count: usize) -> *mut u8;
    fn memmove(dest: *mut u8, src: *const u8, count: usize) -> *mut u8;
    fn memset(dest: *mut u8, value: c_int, count: usize) -> *mut u8;
    fn __dcpu32_syscall(registers: *mut [u32; 6]);
    fn abort() -> !;
}

const SIZE: usize = 80;
const SENTINEL: u8 = 0xa5;
type CopyBytes = unsafe extern "C" fn(*mut u8, *const u8, usize) -> *mut u8;

#[repr(align(16))]
struct Aligned([u8; SIZE]);

fn pattern(index: usize) -> u8 {
    index as u8 * 3 + 1
}

fn check_copy() {
    let copy = black_box::<CopyBytes>(memcpy);
    let source = Aligned(core::array::from_fn(pattern));
    for src in 4..8 {
        for dst in 4..8 {
            for count in 0..=65 {
                let mut dest = Aligned([SENTINEL; SIZE]);
                let out = unsafe { dest.0.as_mut_ptr().add(dst) };
                let input = unsafe { source.0.as_ptr().add(src) };
                assert!(unsafe { copy(out, input, count) } == out);
                for (index, byte) in dest.0.iter().copied().enumerate() {
                    let expected = if (dst..dst + count).contains(&index) {
                        pattern(src + index - dst)
                    } else {
                        SENTINEL
                    };
                    assert!(byte == expected);
                    assert!(source.0[index] == pattern(index));
                }
            }
        }
    }
}

fn check_move() {
    let move_bytes = black_box::<CopyBytes>(memmove);
    for (src, dst) in [(5, 5), (5, 6), (6, 5), (5, 9), (9, 5), (4, 12), (12, 4)] {
        for count in 0..=65 {
            let mut buffer = Aligned(core::array::from_fn(pattern));
            let base = buffer.0.as_mut_ptr();
            let out = unsafe { base.add(dst) };
            assert!(unsafe { move_bytes(out, base.add(src), count) } == out);
            for (index, byte) in buffer.0.iter().copied().enumerate() {
                let previous = if (dst..dst + count).contains(&index) {
                    src + index - dst
                } else {
                    index
                };
                assert!(byte == pattern(previous));
            }
        }
    }
}

fn check_set() {
    let set = black_box(memset as unsafe extern "C" fn(*mut u8, c_int, usize) -> *mut u8);
    let invalid = usize::MAX as *mut u8;
    assert!(unsafe { set(invalid, -1, 0) } == invalid);
    for dst in 4..8 {
        for count in 0..=65 {
            let mut buffer = Aligned([SENTINEL; SIZE]);
            let out = unsafe { buffer.0.as_mut_ptr().add(dst) };
            let value = -0x1200 + count as c_int;
            assert!(unsafe { set(out, value, count) } == out);
            for (index, byte) in buffer.0.iter().copied().enumerate() {
                let expected = if (dst..dst + count).contains(&index) { value as u8 } else { SENTINEL };
                assert!(byte == expected);
            }
        }
    }
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    check_copy();
    check_move();
    check_set();
    unsafe {
        __dcpu32_syscall(&mut [1, 0, u32::from(b'M'), 0, 0, 0]);
        __dcpu32_syscall(&mut [0; 6]);
        abort();
    }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    unsafe { abort() }
}
