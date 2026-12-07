//! Built as an object, then linked by dcpu32-ld into a guest ET_DYN library.
#![no_std]

#[inline(always)]
fn profile_inline_mix(word: u32) -> u32 {
    core::hint::black_box(word.rotate_left(5).wrapping_add(17))
}

#[no_mangle]
#[inline(never)]
pub extern "C" fn profile_library_leaf(mut word: u32) -> u32 {
    for _ in 0..2_500_000 {
        word = profile_inline_mix(word);
    }
    word
}
