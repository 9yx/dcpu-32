//! Process-wide keys and the calling thread's lazily allocated values.
use core::{ffi::c_void, mem, ptr, sync::atomic::{AtomicU32, AtomicUsize, Ordering::*}};
use crate::{config::{PTHREAD_DESTRUCTOR_ITERATIONS, PTHREAD_KEYS_MAX}, vm, EAGAIN, EINVAL, ENOMEM};

pub type Destructor = unsafe extern "C" fn(*mut c_void);
// Guest instruction addresses are nonzero and four-byte aligned.
const NO_DESTRUCTOR: usize = 1;

struct Key {
    callback: AtomicUsize,
    generation: AtomicU32,
}

static KEYS: [Key; PTHREAD_KEYS_MAX] = [const {
    Key { callback: AtomicUsize::new(0), generation: AtomicU32::new(0) }
}; PTHREAD_KEYS_MAX];

#[derive(Copy, Clone)]
struct Value {
    generation: u32,
    data: *mut c_void,
}

fn thread_values() -> *mut *mut Value {
    // Third word in the thread control block.
    unsafe { crate::ffi::__dcpu_errno_location().add(2).cast() }
}

/// # Safety
/// The callback must stay callable while threads may run destructors for this key.
pub unsafe fn create(destructor: Option<Destructor>) -> Result<u32, u32> {
    let callback = destructor.map_or(NO_DESTRUCTOR, |f| f as usize);
    for (index, key) in KEYS.iter().enumerate() {
        if key.callback.compare_exchange(0, callback, AcqRel, Relaxed).is_ok() {
            return Ok(index as u32);
        }
    }
    Err(EAGAIN)
}

pub fn delete(index: u32) -> Result<(), u32> {
    let Some(key) = KEYS.get(index as usize) else { return Err(EINVAL); };
    if key.callback.load(Acquire) == 0 { return Err(EINVAL); }
    // Never wrap a generation back to a value a long-lived thread could hold.
    if key.generation.load(Relaxed) < u32::MAX {
        key.generation.fetch_add(1, Relaxed);
        key.callback.store(0, Release);
    } else {
        key.callback.store(NO_DESTRUCTOR, Release);
    }
    Ok(())
}

/// # Safety
/// A non-null value must satisfy the key destructor’s contract until replaced or destroyed.
pub unsafe fn set(index: u32, data: *const c_void) -> Result<(), u32> {
    let Some(key) = KEYS.get(index as usize) else { return Err(EINVAL); };
    if key.callback.load(Acquire) == 0 { return Err(EINVAL); }
    let head = thread_values();
    unsafe {
        let mut values = head.read();
        if values.is_null() {
            if data.is_null() { return Ok(()); }
            let Ok(page) = vm::mmap(ptr::null_mut(), vm::PAGE_SIZE as usize, vm::PROT_READ | vm::PROT_WRITE,
                vm::MAP_PRIVATE | vm::MAP_ANONYMOUS, -1, 0) else { return Err(ENOMEM); };
            values = page.cast();
            head.write(values);
        }
        values.add(index as usize).write(Value { generation: key.generation.load(Acquire), data: data.cast_mut() });
    }
    Ok(())
}

pub fn get(index: u32) -> *mut c_void {
    let Some(key) = KEYS.get(index as usize) else { return ptr::null_mut(); };
    let values = unsafe { thread_values().read() };
    if values.is_null() || key.callback.load(Acquire) == 0 { return ptr::null_mut(); }
    let value = unsafe { values.add(index as usize).read() };
    if value.generation == key.generation.load(Acquire) { value.data } else { ptr::null_mut() }
}

const _: () = assert!(PTHREAD_KEYS_MAX * mem::size_of::<Value>() <= vm::PAGE_SIZE as usize);

pub(crate) fn destroy_values() {
    let head = thread_values();
    let values = unsafe { head.read() };
    if values.is_null() { return; }
    for _ in 0..PTHREAD_DESTRUCTOR_ITERATIONS {
        let mut invoked = false;
        for (index, key) in KEYS.iter().enumerate() {
            let slot = unsafe { values.add(index) };
            let value = unsafe { slot.read() };
            if value.data.is_null() { continue; }
            let callback = key.callback.load(Acquire);
            if callback <= NO_DESTRUCTOR || key.generation.load(Acquire) != value.generation { continue; }
            unsafe {
                (*slot).data = ptr::null_mut();
                let destructor: Destructor = mem::transmute(callback);
                destructor(value.data);
            }
            invoked = true;
        }
        if !invoked { break; }
    }
    unsafe {
        head.write(ptr::null_mut());
        vm::munmap(values.cast(), vm::PAGE_SIZE as usize).expect("live pthread values mapping");
    }
}
