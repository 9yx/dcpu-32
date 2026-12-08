//! The process's open references to semaphores named by the POSIX service.

use core::{cell::UnsafeCell, ops::Deref, ptr::NonNull};
use dcpu32_os_abi::vm::{END, PAGE_SIZE, START};

use super::Semaphore;
use crate::{
    pathname::named_object_name,
    protocol::{SEM_OPEN, SEM_OPEN_BYTES, SEM_OPEN_EXTENDED, SEM_OPEN_HEADER, SEM_UNLINK},
    signal::{sigfillset, sigprocmask, SIG_BLOCK, SIG_SETMASK},
    tmpfs::SEMAPHORES, transport::call_read_buffer_words,
    AT_FDCWD, EINVAL, EIO, EMFILE,
};

/// One reference to a named semaphore. Dropping it closes the reference.
pub struct NamedSemaphore(NonNull<Semaphore>);

impl NamedSemaphore {
    /// With `O_CREAT`, the mode and value apply only to a newly created object.
    pub fn open(name: &[u8], flags: u32, mode: u32, value: u32) -> Result<Self, u32> {
        open_named(name, flags, mode, value).map(Self)
    }

    /// Remove the name. Open references keep the old semaphore alive.
    pub fn unlink(name: &[u8]) -> Result<(), u32> {
        unlink_named(name)
    }
}

impl Deref for NamedSemaphore {
    type Target = Semaphore;

    fn deref(&self) -> &Semaphore {
        // This reference keeps the mapping alive for the lifetime of the borrow.
        unsafe { self.0.as_ref() }
    }
}

impl Drop for NamedSemaphore {
    fn drop(&mut self) {
        let _ = unsafe { close_named(self.0.as_ptr()) };
    }
}

#[derive(Clone, Copy)]
struct Entry {
    inode: u64,
    address: u32,
    references: u32,
}

impl Entry {
    const EMPTY: Self = Self { inode: 0, address: 0, references: 0 };
}

struct Registry(UnsafeCell<[Entry; SEMAPHORES]>);

// with_registry serializes all borrows with each other and with the fork snapshot.
unsafe impl Sync for Registry {}

static REGISTRY: Registry = Registry(UnsafeCell::new([Entry::EMPTY; SEMAPHORES]));

fn with_registry<T>(operation: impl FnOnce(&mut [Entry; SEMAPHORES]) -> Result<T, u32>) -> Result<T, u32> {
    let previous = sigprocmask(SIG_BLOCK, Some(sigfillset()))?;
    let result = crate::allocator::with_heap_lock(|| operation(unsafe { &mut *REGISTRY.0.get() }));
    sigprocmask(SIG_SETMASK, Some(previous)).expect("restore named semaphore signal mask");
    result
}

pub(crate) fn open_named(name: &[u8], flags: u32, mode: u32, value: u32) -> Result<NonNull<Semaphore>, u32> {
    named_object_name(name)?;
    with_registry(|entries| {
        let mut input = [0; SEM_OPEN_BYTES];
        input[..4].copy_from_slice(&mode.to_le_bytes());
        input[4..8].copy_from_slice(&value.to_le_bytes());
        let mut count = 0u32;
        let mut end = SEM_OPEN_HEADER;
        for entry in entries.iter().filter(|entry| entry.references != 0) {
            input[end..end + 8].copy_from_slice(&entry.inode.to_le_bytes());
            end += 8;
            count += 1;
        }
        input[8..SEM_OPEN_HEADER].copy_from_slice(&(count | SEM_OPEN_EXTENDED).to_le_bytes());
        input[end..end + name.len()].copy_from_slice(name);
        let [_, address, low, high] = call_read_buffer_words(SEM_OPEN, flags, &input[..end + name.len()])?;
        let inode = u64::from(low) | (u64::from(high) << 32);
        let address = if address == 0 {
            let entry = entries.iter_mut().find(|entry| entry.references != 0 && entry.inode == inode).ok_or(EIO)?;
            entry.references = entry.references.checked_add(1).ok_or(EMFILE)?;
            entry.address
        } else {
            if inode == 0 || !(START..END).contains(&address) || address % PAGE_SIZE != 0 {
                return Err(EIO);
            }
            let entry = entries.iter_mut().find(|entry| entry.references == 0).ok_or(EIO)?;
            *entry = Entry { inode, address, references: 1 };
            address
        };
        NonNull::new(address as *mut Semaphore).ok_or(EIO)
    })
}

/// The caller owns an open reference and must stop using it on success.
pub(crate) unsafe fn close_named(semaphore: *mut Semaphore) -> Result<(), u32> {
    with_registry(|entries| {
        let entry = entries.iter_mut()
            .find(|entry| entry.references != 0 && entry.address == semaphore as u32).ok_or(EINVAL)?;
        if entry.references == 1 {
            unsafe { crate::vm::munmap(semaphore.cast(), PAGE_SIZE as usize) }?;
            *entry = Entry::EMPTY;
        } else {
            entry.references -= 1;
        }
        Ok(())
    })
}

pub(crate) fn unlink_named(name: &[u8]) -> Result<(), u32> {
    named_object_name(name)?;
    crate::client::path_at(SEM_UNLINK, AT_FDCWD, name, 0, 0).map(|_| ())
}
