use crate::posix_ipc::invoke;
use dcpu32_os_abi::{GETPGID, GETPPID, GETSID, SETPGID, SETSID};

fn process_call(op: u32, pid: i32, group: i32) -> Result<i32, u32> {
    let reply = invoke(op, pid as u32, [group as u32, 0, 0, 0]);
    if reply.status == 0 {
        Ok(reply.words[0] as i32)
    } else {
        Err(reply.words[0])
    }
}

pub fn getppid() -> Result<i32, u32> {
    process_call(GETPPID, 0, 0)
}

pub fn getpgid(pid: i32) -> Result<i32, u32> {
    process_call(GETPGID, pid, 0)
}

pub fn getpgrp() -> Result<i32, u32> {
    getpgid(0)
}

pub fn setpgid(pid: i32, group: i32) -> Result<(), u32> {
    process_call(SETPGID, pid, group).map(|_| ())
}

pub fn getsid(pid: i32) -> Result<i32, u32> {
    process_call(GETSID, pid, 0)
}

pub fn setsid() -> Result<i32, u32> {
    process_call(SETSID, 0, 0)
}
