use crate::capability::{call, Data, Header};
use dcpu32_os_abi::capability::{GET, SET};

#[no_mangle]
pub extern "C" fn capget(header: *mut Header, data: *mut Data) -> i32 {
    super::status_result(call(GET, header, data))
}

#[no_mangle]
pub extern "C" fn capset(header: *mut Header, data: *const Data) -> i32 {
    super::status_result(call(SET, header, data.cast_mut()))
}
