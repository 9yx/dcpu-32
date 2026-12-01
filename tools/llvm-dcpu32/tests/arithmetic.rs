#![no_std]
#![no_main]

mod soft_float;

#[cfg(not(all(target_arch = "dcpu32", target_os = "none", target_pointer_width = "32",
              target_endian = "little", target_has_atomic = "32")))]
compile_error!("this guest requires the native DCPU32 Rust target");

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    unsafe extern "C" { fn abort() -> !; }
    unsafe { abort() }
}

// Six word-sized arguments force the last two across the stack ABI.
#[no_mangle]
pub extern "C" fn rust_mix(x: u32, y: u32, bias: u32, sub: u32, count: u32, extra: u32) -> u32 {
    x.wrapping_mul(31)
        .wrapping_add(y ^ (y >> 9))
        .rotate_left(7)
        .wrapping_add(bias)
        .wrapping_sub(sub)
        .wrapping_add((count & 31) << 2)
        .wrapping_add(extra >> 20)
}

#[no_mangle]
pub extern "C" fn rust_predicates(x: u32, y: u32) -> u32 {
    let a = x as i32;
    let b = y as i32;
    (x == y) as u32
        | (((x != y) as u32) << 1)
        | (((x < y) as u32) << 2)
        | (((x <= y) as u32) << 3)
        | (((x > y) as u32) << 4)
        | (((x >= y) as u32) << 5)
        | (((a < b) as u32) << 6)
        | (((a <= b) as u32) << 7)
        | (((a > b) as u32) << 8)
        | (((a >= b) as u32) << 9)
}

#[no_mangle]
pub extern "C" fn rust_mul_overflow(x: u32, y: u32) -> u32 {
    let unsigned = x.checked_mul(y).is_none();
    let signed = (x as i32).checked_mul(y as i32).is_none();
    u32::from(unsigned) | (u32::from(signed) << 1)
}
