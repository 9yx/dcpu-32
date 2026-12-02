use core::{ffi::c_int, ptr};

use super::{failure, status_result, EFAULT};
use crate::{
    protocol::*,
    sysv_semaphore::{self as service, SemaphoreOperation, SemaphoreSetStatus, OPERATIONS_MAX, SEMAPHORES_MAX},
    E2BIG, EINVAL, ERANGE,
};

#[derive(Clone, Copy)]
#[repr(C)]
pub struct SemBuf {
    pub sem_num: u16,
    pub sem_op: i16,
    pub sem_flg: i16,
}

#[no_mangle]
pub extern "C" fn semget(key: c_int, count: c_int, flags: c_int) -> c_int {
    let result = usize::try_from(count).map_err(|_| EINVAL)
        .and_then(|count| service::semget(key, count, flags as u32));
    result.unwrap_or_else(|errno| failure(errno as c_int) as c_int)
}

#[no_mangle]
pub unsafe extern "C" fn semop(id: c_int, input: *mut SemBuf, count: usize) -> c_int {
    if count > OPERATIONS_MAX {
        return failure(E2BIG as c_int) as c_int;
    }
    if count == 0 || input.is_null() {
        return failure(if count == 0 { EINVAL as c_int } else { EFAULT }) as c_int;
    }
    let mut ops = [SemaphoreOperation::default(); OPERATIONS_MAX];
    for (i, dst) in ops[..count].iter_mut().enumerate() {
        let src = unsafe { input.add(i).read_unaligned() };
        let flags = src.sem_flg as u16;
        if flags & !(SYSV_NOWAIT as u16 | SYSV_SEM_UNDO) != 0 {
            return failure(EINVAL as c_int) as c_int;
        }
        *dst = SemaphoreOperation {
            index: src.sem_num, delta: src.sem_op,
            nowait: flags & SYSV_NOWAIT as u16 != 0, undo: flags & SYSV_SEM_UNDO != 0,
        };
    }
    status_result(service::semop(id, &ops[..count]))
}

#[no_mangle]
pub unsafe extern "C" fn semctl(id: c_int, index: c_int, command: c_int, mut args: ...) -> c_int {
    let command = command as u32;
    let result = match command {
        SEM_RMID => service::remove(id).map(|()| 0),
        SEM_GETPID | SEM_GETVAL | SEM_GETNCNT | SEM_GETZCNT => service::query(id, index as usize, command),
        SEM_SETVAL | SEM_SETALL | SEM_GETALL | SEM_SET | SEM_STAT => {
            // Every member of the C union semun occupies one DCPU-32 ABI word.
            let argument = unsafe { args.next_arg::<u32>() };
            unsafe { control_argument(id, index as usize, command, argument) }.map(|()| 0)
        }
        _ => Err(EINVAL),
    };
    result.map_or_else(|errno| failure(errno as c_int) as c_int, |value| value as c_int)
}

unsafe fn control_argument(id: c_int, index: usize, command: u32, argument: u32) -> Result<(), u32> {
    if command == SEM_SETVAL {
        return service::set_value(id, index, u16::try_from(argument).map_err(|_| ERANGE)?);
    }
    if argument == 0 {
        return Err(EFAULT as u32);
    }
    let status = argument as *mut SemaphoreSetStatus;
    match command {
        SEM_SET => unsafe {
            service::set_permissions(
                id,
                ptr::addr_of!((*status).permissions.owner).read_unaligned(),
                ptr::addr_of!((*status).permissions.group).read_unaligned(),
                ptr::addr_of!((*status).permissions.mode).read_unaligned(),
            )
        },
        SEM_STAT => service::status(id).map(|value| unsafe { status.write_unaligned(value) }),
        SEM_GETALL => {
            let mut values = [0; SEMAPHORES_MAX];
            let count = service::values(id, &mut values)?;
            unsafe { ptr::copy_nonoverlapping(values.as_ptr(), argument as *mut u16, count) };
            Ok(())
        }
        SEM_SETALL => {
            let count = service::alter_count(id)?;
            let values = unsafe { core::slice::from_raw_parts(argument as *const u16, count) };
            service::set_values(id, values)
        }
        _ => Err(EINVAL),
    }
}
