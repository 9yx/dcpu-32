//! scandir owns its copies independently of the directory stream.
use core::{ffi::{c_char, c_int}, mem, ptr};

use crate::{
    allocator::{allocate, release, ALIGN},
    dirent::DirEntry,
    EINVAL, ENOMEM, EOVERFLOW,
};

use super::{grow_buffer, Directory};
use crate::ffi::{array::sort, failure};

type Select = unsafe extern "C" fn(*const DirEntry) -> c_int;
type Compare = unsafe extern "C" fn(*mut *const DirEntry, *mut *const DirEntry) -> c_int;

struct Entries {
    items: *mut *mut DirEntry,
    len: usize,
    capacity: usize,
}

impl Entries {
    fn reserve(&mut self) -> Result<(), u32> {
        let need = (self.len + 1)
            .checked_mul(mem::size_of::<*mut DirEntry>())
            .ok_or(EOVERFLOW)?;
        if need > self.capacity {
            let (address, capacity) = unsafe { grow_buffer(self.items.cast(), need)? };
            self.items = address.cast();
            self.capacity = capacity;
        }
        Ok(())
    }

    unsafe fn push(&mut self, entry: *const DirEntry) -> Result<(), u32> {
        if self.len == c_int::MAX as usize {
            return Err(EOVERFLOW);
        }
        self.reserve()?;
        let copy = allocate(mem::size_of::<DirEntry>(), ALIGN).cast::<DirEntry>();
        if copy.is_null() {
            return Err(ENOMEM);
        }
        unsafe {
            ptr::copy_nonoverlapping(entry, copy, 1);
            self.items.add(self.len).write(copy);
        }
        self.len += 1;
        Ok(())
    }
}

impl Drop for Entries {
    fn drop(&mut self) {
        for index in 0..self.len {
            unsafe { release(self.items.add(index).read().cast()) };
        }
        unsafe { release(self.items.cast()) };
    }
}

/// Bytewise comparator for SDK callers. The C archive exports the locale-aware
/// comparator alongside `strcoll`.
pub unsafe extern "C" fn alphasort(left: *mut *const DirEntry, right: *mut *const DirEntry) -> c_int {
    unsafe { (**left).name().cmp((**right).name()) as c_int }
}

#[no_mangle]
pub unsafe extern "C" fn scandir(
    path: *const c_char,
    list: *mut *mut *mut DirEntry,
    select: Option<Select>,
    compare: Option<Compare>,
) -> c_int {
    let result = (|| {
        if list.is_null() {
            return Err(EINVAL);
        }
        let dir = unsafe { Directory::open(path)? };
        let mut entries = Entries { items: ptr::null_mut(), len: 0, capacity: 0 };
        let scan = (|| {
            while let Some(entry) = unsafe { (*dir).read()? } {
                if select.is_none_or(|accept| unsafe { accept(entry) != 0 }) {
                    unsafe { entries.push(entry)? };
                }
            }
            if entries.items.is_null() {
                entries.reserve()?;
            }
            Ok(())
        })();
        let close = unsafe { Directory::close(dir) };
        scan.and(close)?;
        if let Some(compare) = compare {
            let width = mem::size_of::<*mut DirEntry>();
            // scandir's callback receives pointers to copies of the dirent pointers.
            unsafe {
                sort(entries.items.cast(), entries.len, width, |left, right| {
                    let mut left = left.cast::<*const DirEntry>().read();
                    let mut right = right.cast::<*const DirEntry>().read();
                    compare(&mut left, &mut right) < 0
                });
            }
        }
        let items = mem::replace(&mut entries.items, ptr::null_mut());
        let count = mem::take(&mut entries.len);
        unsafe { list.write(items) };
        Ok(count as c_int)
    })();
    result.unwrap_or_else(|error| failure(error as c_int) as c_int)
}
