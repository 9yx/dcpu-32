#![no_std]
#![no_main]

use core::{ffi::c_int, hint::black_box};

unsafe extern "C" {
    fn memcpy(dest: *mut u8, src: *const u8, count: usize) -> *mut u8;
    fn memmove(dest: *mut u8, src: *const u8, count: usize) -> *mut u8;
    fn memset(dest: *mut u8, value: c_int, count: usize) -> *mut u8;
    fn memcmp(left: *const u8, right: *const u8, count: usize) -> c_int;
    fn bcmp(left: *const u8, right: *const u8, count: usize) -> c_int;
    fn __dcpu32_syscall(registers: *mut [u32; 6]);
    fn abort() -> !;
}

const SIZE: usize = 80;
const SENTINEL: u8 = 0xa5;
type CopyBytes = unsafe extern "C" fn(*mut u8, *const u8, usize) -> *mut u8;
type CompareBytes = unsafe extern "C" fn(*const u8, *const u8, usize) -> c_int;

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

fn check_compare() {
    let compare = black_box::<CompareBytes>(memcmp);
    let equal = black_box::<CompareBytes>(bcmp);
    assert!(unsafe { compare(1 as *const u8, usize::MAX as *const u8, 0) } == 0);
    assert!(unsafe { equal(1 as *const u8, usize::MAX as *const u8, 0) } == 0);
    let source = Aligned([0x80; SIZE]);
    for src in 4..8 {
        let left = unsafe { source.0.as_ptr().add(src) };
        for dst in 4..8 {
            for count in 0..=65 {
                let mut other = Aligned([SENTINEL; SIZE]);
                other.0[dst..dst + count].fill(0x80);
                let right = unsafe { other.0.as_ptr().add(dst) };
                assert!(unsafe { compare(left, right, count) } == 0);
                assert!(unsafe { equal(left, right, count) } == 0);
            }
            for count in [1, 4, 15, 16, 19, 32, 63, 65] {
                for position in [0, 1, 2, 3, 4, count / 2, count - 1] {
                    if position >= count {
                        continue;
                    }
                    let mut other = Aligned([0x80; SIZE]);
                    other.0[dst + position] = 0xff;
                    if position + 1 < count {
                        // A later difference would give the opposite ordering.
                        other.0[dst + position + 1] = 0;
                    }
                    let right = unsafe { other.0.as_ptr().add(dst) };
                    assert!(unsafe { compare(left, right, count) } < 0);
                    assert!(unsafe { compare(right, left, count) } > 0);
                    assert!(unsafe { equal(left, right, count) } != 0);
                }
            }
        }
    }
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    check_copy();
    check_move();
    check_set();
    check_compare();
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
