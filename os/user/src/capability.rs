//! Ask the kernel for the capability sets of an authenticated guest task.
use dcpu32_os_abi::capability as abi;
pub use dcpu32_os_abi::capability::{Data, Header};

pub(crate) fn call(op: u32, header: *mut Header, data: *mut Data) -> Result<(), u32> {
    let reply = crate::transport::invoke(op, header as u32, [data as u32, 0, 0, 0]);
    if reply.status == 0 {
        Ok(())
    } else {
        Err(reply.words[0])
    }
}

pub fn capable(tid: u32, bit: u32) -> Result<bool, u32> {
    if bit >= 64 {
        return Err(crate::EINVAL);
    }
    let mut header = Header {
        version: abi::VERSION_3,
        pid: tid as i32,
    };
    let mut data = [Data::default(); 2];
    call(abi::GET, &mut header, data.as_mut_ptr())?;
    Ok(data[(bit / 32) as usize].effective & (1 << (bit % 32)) != 0)
}
