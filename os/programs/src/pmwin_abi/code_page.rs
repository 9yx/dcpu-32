use core::{cmp::Ordering, ffi::CStr, ptr, slice};

use dcpu32_user::encoding::pm::{CodePage, CountryProfile, AVAILABLE, DEFAULT};
use dcpu32_win_user::pmwin::Thread;

pub(super) fn error(thread: &Thread<'_>, code: u16) -> u32 {
    thread.record_error(0x0008_0000 | u32::from(code), &[c"Invalid Presentation Manager code-page request."]);
    0
}

pub(super) extern "C" fn query_process() -> u32 {
    DEFAULT
}

pub(super) unsafe extern "C" fn query_list(
    thread: &Thread<'_>, anchor: u32, capacity: u32, output: *mut u32,
) -> u32 {
    if !thread.valid_anchor(anchor) { return error(thread, 0x104a); }
    let count = (capacity as usize).min(AVAILABLE.len());
    if count != 0 {
        if output.is_null() { return error(thread, 0x1003); }
        unsafe { ptr::copy_nonoverlapping(AVAILABLE.as_ptr(), output, count); }
    }
    AVAILABLE.len() as u32
}

fn translation(thread: &Thread<'_>, anchor: u32, from: u32, to: u32) -> Option<(CodePage, CodePage)> {
    if !thread.valid_anchor(anchor) {
        error(thread, 0x104a);
        return None;
    }
    let Some(source) = CodePage::from_id(from) else {
        error(thread, 0x101d);
        return None;
    };
    let Some(destination) = CodePage::from_id(to) else {
        error(thread, 0x101e);
        return None;
    };
    Some((source, destination))
}

pub(super) extern "C" fn translate_char(
    thread: &Thread<'_>, anchor: u32, from: u32, byte: u8, to: u32,
) -> u8 {
    translation(thread, anchor, from, to).map_or(0, |(source, destination)| source.translate(byte, destination))
}

pub(super) unsafe extern "C" fn translate_string(
    thread: &Thread<'_>, anchor: u32, from: u32, input: *const u8, to: u32, capacity: u32, output: *mut u8,
) -> u32 {
    let Some((source, destination)) = translation(thread, anchor, from, to) else { return 0; };
    if input.is_null() || output.is_null() { return error(thread, 0x100b); }
    let Some(length) = (0..capacity as usize).find(|&offset| unsafe { input.add(offset).read() == 0 }) else {
        return error(thread, 0x1003);
    };
    unsafe {
        ptr::copy(input, output, length);
        for offset in 0..length {
            let byte = output.add(offset);
            byte.write(source.translate(byte.read(), destination));
        }
        output.add(length).write(0);
    }
    1
}

fn profile(thread: &Thread<'_>, anchor: u32, page: u32, country: u32) -> Option<CountryProfile> {
    if !thread.valid_anchor(anchor) {
        error(thread, 0x104a);
        return None;
    }
    let profile = CountryProfile::new(country, page);
    if profile.is_none() { error(thread, 0x1003); }
    profile
}

pub(super) unsafe extern "C" fn compare_strings(
    thread: &Thread<'_>, anchor: u32, page: u32, country: u32, left: *const u8, right: *const u8, reserved: u32,
) -> u32 {
    let Some(profile) = profile(thread, anchor, page, country) else { return 0; };
    if reserved != 0 { return error(thread, 0x1003); }
    if left.is_null() || right.is_null() { return error(thread, 0x100b); }
    let left = unsafe { CStr::from_ptr(left.cast()) }.to_bytes();
    let right = unsafe { CStr::from_ptr(right.cast()) }.to_bytes();
    match profile.compare(left, right) {
        Ordering::Equal => 1,
        Ordering::Less => 2,
        Ordering::Greater => 3,
    }
}

pub(super) unsafe extern "C" fn upper(
    thread: &Thread<'_>, anchor: u32, page: u32, country: u32, text: *mut u8,
) -> u32 {
    let Some(profile) = profile(thread, anchor, page, country) else { return 0; };
    if text.is_null() { return error(thread, 0x100b); }
    let length = unsafe { CStr::from_ptr(text.cast()) }.count_bytes();
    for byte in unsafe { slice::from_raw_parts_mut(text, length) } {
        *byte = profile.uppercase(*byte);
    }
    length as u32
}

pub(super) extern "C" fn upper_char(thread: &Thread<'_>, anchor: u32, page: u32, country: u32, byte: u32) -> u32 {
    let Some(profile) = profile(thread, anchor, page, country) else { return 0; };
    let Ok(byte) = u8::try_from(byte) else { return error(thread, 0x1003); };
    profile.uppercase(byte).into()
}

fn can_walk(thread: &Thread<'_>, anchor: u32, page: u32) -> bool {
    if !thread.valid_anchor(anchor) {
        error(thread, 0x104a);
        return false;
    }
    if page != 0 && CodePage::from_id(page).is_none() {
        error(thread, 0x101d);
        return false;
    }
    true
}

pub(super) unsafe extern "C" fn next_char(
    thread: &Thread<'_>, anchor: u32, page: u32, _country: u32, current: *const u8,
) -> *const u8 {
    if !can_walk(thread, anchor, page) { return ptr::null(); }
    if current.is_null() {
        error(thread, 0x100b);
        return ptr::null();
    }
    unsafe { current.add(usize::from(current.read() != 0)) }
}

pub(super) unsafe extern "C" fn prev_char(
    thread: &Thread<'_>, anchor: u32, page: u32, _country: u32, start: *const u8, current: *const u8,
) -> *const u8 {
    if !can_walk(thread, anchor, page) { return ptr::null(); }
    if start.is_null() || current.is_null() {
        error(thread, 0x100b);
        return ptr::null();
    }
    let length = unsafe { CStr::from_ptr(start.cast()) }.count_bytes();
    match current.addr().checked_sub(start.addr()) {
        Some(index) if index <= length => unsafe { start.add(index.saturating_sub(1)) },
        _ => {
            error(thread, 0x165a);
            ptr::null()
        }
    }
}
