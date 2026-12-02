//! C array algorithms with runtime element widths and caller-owned storage.
use core::{
    ffi::{c_int, c_void},
    ptr,
};

pub(super) type Compare = unsafe extern "C" fn(*const c_void, *const c_void) -> c_int;
type CompareWithContext = unsafe extern "C" fn(*const c_void, *const c_void, *mut c_void) -> c_int;

/// # Safety
/// The array must provide writable storage for `count` elements of `width`
/// bytes. The comparator must order these elements without modifying the array.
#[no_mangle]
pub unsafe extern "C" fn qsort(
    base: *mut c_void,
    count: usize,
    width: usize,
    compare: Option<Compare>,
) {
    let Some(compare) = compare else { return };
    if count < 2 || !valid_elements(count, width) {
        return;
    }
    unsafe {
        sort(base.cast(), count, width, |left, right| {
            compare(left.cast(), right.cast()) < 0
        });
    }
}

/// # Safety
/// The array and comparison ordering must meet the requirements of [qsort].
/// The context must be valid for every call to the comparator.
#[no_mangle]
pub unsafe extern "C" fn qsort_r(
    base: *mut c_void,
    count: usize,
    width: usize,
    compare: Option<CompareWithContext>,
    context: *mut c_void,
) {
    let Some(compare) = compare else { return };
    if count < 2 || !valid_elements(count, width) {
        return;
    }
    unsafe {
        sort(base.cast(), count, width, |left, right| {
            compare(left.cast(), right.cast(), context) < 0
        });
    }
}

/// # Safety
/// The array must be readable for `count` elements of `width` bytes. The key
/// and elements must be valid for the comparator, with matching elements
/// between the elements that compare less and greater than the key.
#[no_mangle]
pub unsafe extern "C" fn bsearch(
    key: *const c_void,
    base: *const c_void,
    count: usize,
    width: usize,
    compare: Option<Compare>,
) -> *mut c_void {
    let Some(compare) = compare else { return ptr::null_mut() };
    if !valid_elements(count, width) {
        return ptr::null_mut();
    }
    let (mut first, mut end) = (0, count);
    while first < end {
        let middle = first + (end - first) / 2;
        // SAFETY: middle is a valid index in the caller's array.
        let element = unsafe { base.cast::<u8>().add(middle * width).cast() };
        match unsafe { compare(key, element) } {
            order if order < 0 => end = middle,
            0 => return element.cast_mut(),
            _ => first = middle + 1,
        }
    }
    ptr::null_mut()
}

/// # Safety
/// The count must be readable. The array must contain that many readable
/// elements of `width` bytes. The key and elements must be valid for the
/// comparator, which must preserve the count and storage.
#[no_mangle]
pub unsafe extern "C" fn lfind(
    key: *const c_void,
    base: *const c_void,
    count: *mut usize,
    width: usize,
    compare: Compare,
) -> *mut c_void {
    let count = unsafe { count.read() };
    if !valid_elements(count, width) {
        return ptr::null_mut();
    }
    unsafe { find_element(key, base, count, width, compare) }.cast_mut()
}

/// # Safety
/// The arguments must meet the requirements of [lfind]. The count must
/// also be writable. In the absence of a match, the array must have room
/// for one more element, and the key must be readable for `width` bytes.
#[no_mangle]
pub unsafe extern "C" fn lsearch(
    key: *const c_void,
    base: *mut c_void,
    count: *mut usize,
    width: usize,
    compare: Compare,
) -> *mut c_void {
    let len = unsafe { count.read() };
    if !valid_elements(len, width) {
        return ptr::null_mut();
    }
    let found = unsafe { find_element(key, base, len, width, compare) };
    if !found.is_null() {
        return found.cast_mut();
    }
    if !valid_elements(len + 1, width) {
        return ptr::null_mut();
    }
    unsafe {
        let entry = base.cast::<u8>().add(len * width);
        ptr::copy(key.cast::<u8>(), entry, width);
        count.write(len + 1);
        entry.cast()
    }
}

unsafe fn find_element(
    key: *const c_void,
    base: *const c_void,
    count: usize,
    width: usize,
    compare: Compare,
) -> *const c_void {
    for index in 0..count {
        let entry = unsafe { base.cast::<u8>().add(index * width).cast() };
        if unsafe { compare(key, entry) } == 0 {
            return entry;
        }
    }
    ptr::null()
}

fn valid_elements(count: usize, width: usize) -> bool {
    width != 0 && count.checked_mul(width).is_some_and(|bytes| bytes <= isize::MAX as usize)
}

/// Build a max heap, then move its largest element into the sorted suffix.
///
/// # Safety
/// The caller must provide a writable, contiguous array of disjoint elements.
/// Comparing element addresses must preserve the array.
pub(super) unsafe fn sort(
    base: *mut u8,
    count: usize,
    width: usize,
    mut less: impl FnMut(*const u8, *const u8) -> bool,
) {
    let mut sift = |mut parent: usize, end: usize| {
        while parent < end / 2 {
            let mut child = 2 * parent + 1;
            unsafe {
                let mut largest = base.add(child * width);
                if child + 1 < end && less(largest, largest.add(width)) {
                    child += 1;
                    largest = largest.add(width);
                }
                let current = base.add(parent * width);
                if !less(current, largest) {
                    break;
                }
                ptr::swap_nonoverlapping(current, largest, width);
            }
            parent = child;
        }
    };
    for parent in (0..count / 2).rev() {
        sift(parent, count);
    }
    for end in (1..count).rev() {
        unsafe { ptr::swap_nonoverlapping(base, base.add(end * width), width) };
        sift(0, end);
    }
}
