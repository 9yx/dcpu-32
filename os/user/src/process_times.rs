use dcpu32_os_abi::PROCESS_TIMES;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProcessTimes {
    pub user: i32,
    pub system: i32,
    pub children_user: i32,
    pub children_system: i32,
}

/// Return elapsed board time and CPU counters in sysconf(SC_CLK_TCK) units.
pub fn times() -> Result<(i32, ProcessTimes), u32> {
    let reply = crate::transport::invoke(PROCESS_TIMES, 0, [0; 4]);
    if reply.status != 0 {
        return Err(if reply.words[0] == 0 { crate::EIO } else { reply.words[0] });
    }
    let [user, system, children_user, children_system] = reply.words.map(|ticks| ticks as i32);
    Ok((reply.endpoint as i32, ProcessTimes { user, system, children_user, children_system }))
}
