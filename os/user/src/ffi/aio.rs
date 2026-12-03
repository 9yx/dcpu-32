use core::{ffi::{c_int, c_void}, ptr, slice};

use super::{failure, read_timespec, status_result, EFAULT};
use crate::{
    aio::{self, BatchRequest, Cancellation, Operation},
    time::{SignalEvent, Timespec},
    EINVAL, EIO, EOPNOTSUPP, O_DSYNC, O_SYNC,
};
use dcpu32_os_abi::{SIGEV_NONE, SIGEV_SIGNAL, SIGEV_THREAD};

const LIO_READ: i32 = 0;
const LIO_WRITE: i32 = 1;
const LIO_NOP: i32 = 2;
const LIO_WAIT: i32 = 0;
const LIO_NOWAIT: i32 = 1;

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

unsafe fn check_notification(event: *const SignalEvent) -> Result<(), u32> {
    let notify = unsafe { ptr::addr_of!((*event).sigev_notify).read() } as u32;
    match notify {
        SIGEV_NONE => Ok(()),
        SIGEV_SIGNAL | SIGEV_THREAD => Err(EOPNOTSUPP),
        _ => Err(EINVAL),
    }
}

unsafe fn submit(request: *mut Aiocb, operation: Operation) -> Result<(), u32> {
    unsafe { check_notification(ptr::addr_of!((*request).aio_sigevent)) }?;
    let fd = unsafe { ptr::addr_of!((*request).aio_fildes).read() };
    unsafe { aio::submit(request.addr(), fd, operation) }
}

unsafe fn transfer_operation(request: *mut Aiocb, writing: bool) -> Result<Operation, u32> {
    if unsafe { ptr::addr_of!((*request).aio_reqprio).read() } != 0 { return Err(EINVAL); }
    let buffer = unsafe { ptr::addr_of!((*request).aio_buf).read() }.cast::<u8>();
    let len = unsafe { ptr::addr_of!((*request).aio_nbytes).read() };
    let offset = unsafe { ptr::addr_of!((*request).aio_offset).read() };
    Ok(if writing {
        Operation::Write { buffer, len, offset }
    } else {
        Operation::Read { buffer, len, offset }
    })
}

unsafe fn transfer(request: *mut Aiocb, writing: bool) -> Result<(), u32> {
    if request.is_null() { return Err(EFAULT as u32); }
    let operation = unsafe { transfer_operation(request, writing) }?;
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

unsafe fn submit_list(
    mode: c_int, list: *const *mut Aiocb, count: c_int, event: *mut SignalEvent,
) -> Result<(), u32> {
    if !matches!(mode, LIO_WAIT | LIO_NOWAIT) || count < 0 || count as usize > aio::LIST_MAX {
        return Err(EINVAL);
    }
    if mode == LIO_NOWAIT && !event.is_null() {
        unsafe { check_notification(event) }?;
    }
    if count == 0 { return Ok(()); }
    if list.is_null() { return Err(EFAULT as u32); }
    let list = unsafe { slice::from_raw_parts(list, count as usize) };
    let mut keys = [0; aio::LIST_MAX];
    let mut requests = [BatchRequest { key: 0, operation: Err(EINVAL) }; aio::LIST_MAX];
    let mut len = 0;
    for &request in list.iter().filter(|request| !request.is_null()) {
        let writing = match unsafe { ptr::addr_of!((*request).aio_lio_opcode).read() } {
            LIO_NOP => continue,
            LIO_READ => false,
            LIO_WRITE => true,
            _ => return Err(EINVAL),
        };
        let operation = unsafe {
            check_notification(ptr::addr_of!((*request).aio_sigevent))
                .and_then(|()| transfer_operation(request, writing))
                .map(|operation| (ptr::addr_of!((*request).aio_fildes).read(), operation))
        };
        keys[len] = request.addr();
        requests[len] = BatchRequest { key: keys[len], operation };
        len += 1;
    }
    let outcome = unsafe { aio::submit_batch(&requests[..len]) }?;
    if mode == LIO_WAIT && aio::wait_all(&keys[..len])? {
        return outcome.and(Err(EIO));
    }
    outcome
}

#[no_mangle]
pub unsafe extern "C" fn lio_listio(
    mode: c_int, list: *const *mut Aiocb, count: c_int, event: *mut SignalEvent,
) -> c_int {
    status_result(unsafe { submit_list(mode, list, count, event) })
}
