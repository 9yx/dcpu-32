use core::{ffi::{c_int, c_void}, ptr, slice};

use super::{failure, read_timespec, status_result, EFAULT};
use crate::{
    aio::{self, Cancellation, Operation},
    time::{SignalEvent, Timespec},
    EINVAL, EOPNOTSUPP, O_DSYNC, O_SYNC,
};
use dcpu32_os_abi::{SIGEV_NONE, SIGEV_SIGNAL, SIGEV_THREAD};

#[repr(C)]
pub struct Aiocb {
    aio_fildes: c_int,
    aio_offset: i64,
    aio_buf: *mut c_void,
    aio_nbytes: usize,
    aio_reqprio: c_int,
    aio_sigevent: SignalEvent,
    aio_lio_opcode: c_int,
}

#[no_mangle]
pub extern "C" fn aio_cancel(fd: c_int, request: *mut Aiocb) -> c_int {
    let key = (!request.is_null()).then_some(request.addr());
    match aio::cancel_fd(fd, key) {
        Ok(Cancellation::Canceled) => 0,
        Ok(Cancellation::Running) => 1,
        Ok(Cancellation::Done) => 2,
        Err(error) => failure(error as c_int) as c_int,
    }
}

unsafe fn submit(request: *mut Aiocb, operation: Operation) -> Result<(), u32> {
    let notify = unsafe { ptr::addr_of!((*request).aio_sigevent.sigev_notify).read() } as u32;
    match notify {
        SIGEV_NONE => (),
        SIGEV_SIGNAL | SIGEV_THREAD => return Err(EOPNOTSUPP),
        _ => return Err(EINVAL),
    }
    let fd = unsafe { ptr::addr_of!((*request).aio_fildes).read() };
    unsafe { aio::submit(request.addr(), fd, operation) }
}

unsafe fn transfer(request: *mut Aiocb, writing: bool) -> Result<(), u32> {
    if request.is_null() { return Err(EFAULT as u32); }
    if unsafe { ptr::addr_of!((*request).aio_reqprio).read() } != 0 { return Err(EINVAL); }
    let buffer = unsafe { ptr::addr_of!((*request).aio_buf).read() }.cast::<u8>();
    let len = unsafe { ptr::addr_of!((*request).aio_nbytes).read() };
    let offset = unsafe { ptr::addr_of!((*request).aio_offset).read() };
    let operation = if writing {
        Operation::Write { buffer, len, offset }
    } else {
        Operation::Read { buffer, len, offset }
    };
    unsafe { submit(request, operation) }
}

#[no_mangle]
pub unsafe extern "C" fn aio_read(request: *mut Aiocb) -> c_int {
    status_result(unsafe { transfer(request, false) })
}

#[no_mangle]
pub unsafe extern "C" fn aio_write(request: *mut Aiocb) -> c_int {
    status_result(unsafe { transfer(request, true) })
}

#[no_mangle]
pub unsafe extern "C" fn aio_fsync(op: c_int, request: *mut Aiocb) -> c_int {
    if request.is_null() { return failure(EFAULT) as c_int; }
    let data_only = match op as u32 {
        O_DSYNC => true,
        O_SYNC => false,
        _ => return failure(EINVAL as c_int) as c_int,
    };
    status_result(unsafe { submit(request, Operation::Sync { data_only }) })
}

#[no_mangle]
pub extern "C" fn aio_error(request: *const Aiocb) -> c_int {
    aio::status(request.addr()).map_or_else(|errno| failure(errno as c_int) as c_int, |status| status as c_int)
}

#[no_mangle]
pub extern "C" fn aio_return(request: *mut Aiocb) -> isize {
    match aio::take(request.addr()) {
        Ok(Ok(bytes)) => bytes as isize,
        Ok(Err(_)) => -1, // The asynchronous error is available through aio_error.
        Err(error) => failure(error as c_int),
    }
}

#[no_mangle]
pub unsafe extern "C" fn aio_suspend(
    list: *const *const Aiocb, count: c_int, timeout: *const Timespec,
) -> c_int {
    if count < 0 || count as usize > isize::MAX as usize / size_of::<*const Aiocb>() {
        return failure(EINVAL as c_int) as c_int;
    }
    let list = if count == 0 {
        &[]
    } else {
        if list.is_null() { return failure(EFAULT) as c_int; }
        unsafe { slice::from_raw_parts(list, count as usize) }
    };
    let timeout = (!timeout.is_null()).then(|| unsafe { read_timespec(timeout) });
    status_result(aio::wait_keys(list.iter().map(|request| request.addr()), timeout))
}
