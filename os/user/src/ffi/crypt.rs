//! C ABI for the legacy XSI encoding routines.

use core::{ffi::{c_char, c_int}, ptr, slice};

use crate::{legacy_des, pthread::Mutex, EINVAL};

static STATE_LOCK: Mutex = Mutex::new();
static mut BLOCK_KEY: u64 = 0;
static mut HASH_RESULT: [u8; 14] = [0; 14];

pub(crate) fn reset_lock_in_child() {
    STATE_LOCK.reset_in_child();
}

fn with_state<T>(operation: impl FnOnce() -> T) -> T {
    STATE_LOCK.lock().expect("private crypt mutex");
    let result = operation();
    STATE_LOCK.unlock().expect("private crypt mutex");
    result
}

fn read_bits(bits: &[u8]) -> Option<u64> {
    bits.iter().try_fold(0, |value, &bit| {
        (bit <= 1).then_some((value << 1) | u64::from(bit))
    })
}

/// # Safety
/// Non-null key and salt must point to readable NUL-terminated strings.
/// The returned buffer is overwritten by a subsequent successful call.
#[no_mangle]
pub unsafe extern "C" fn crypt(key: *const c_char, salt: *const c_char) -> *mut c_char {
    if key.is_null() || salt.is_null() {
        super::failure(super::EFAULT);
        return ptr::null_mut();
    }

    with_state(|| {
        let first = unsafe { salt.cast::<u8>().read() };
        if first == 0 {
            super::failure(EINVAL as c_int);
            return ptr::null_mut();
        }
        let setting = [first, unsafe { salt.cast::<u8>().add(1).read() }];
        let mut password = [0; 8];
        for (index, out) in password.iter_mut().enumerate() {
            let byte = unsafe { key.cast::<u8>().add(index).read() };
            if byte == 0 {
                break;
            }
            *out = byte;
        }
        let Some(result) = legacy_des::password_hash(&password, setting) else {
            super::failure(EINVAL as c_int);
            return ptr::null_mut();
        };

        unsafe { (&raw mut HASH_RESULT).write(result) };
        (&raw mut HASH_RESULT).cast()
    })
}

/// # Safety
/// A non-null key must be readable for 64 bytes.
#[no_mangle]
pub unsafe extern "C" fn setkey(key: *const c_char) {
    if key.is_null() {
        super::failure(super::EFAULT);
        return;
    }
    let bits = unsafe { slice::from_raw_parts(key.cast::<u8>(), 64) };
    let Some(key) = read_bits(bits) else {
        super::failure(EINVAL as c_int);
        return;
    };
    with_state(|| unsafe { (&raw mut BLOCK_KEY).write(key) });
}

/// # Safety
/// A non-null block must be readable and writable for 64 bytes.
#[no_mangle]
pub unsafe extern "C" fn encrypt(block: *mut c_char, flag: c_int) {
    if block.is_null() {
        super::failure(super::EFAULT);
        return;
    }
    if flag != 0 && flag != 1 {
        super::failure(EINVAL as c_int);
        return;
    }

    let bits = unsafe { slice::from_raw_parts_mut(block.cast::<u8>(), 64) };
    let Some(value) = read_bits(bits) else {
        super::failure(EINVAL as c_int);
        return;
    };
    let key = with_state(|| unsafe { (&raw const BLOCK_KEY).read() });
    let result = legacy_des::crypt_block(value, key, flag == 1);
    for (index, bit) in bits.iter_mut().enumerate() {
        *bit = ((result >> (63 - index)) & 1) as u8;
    }
}
