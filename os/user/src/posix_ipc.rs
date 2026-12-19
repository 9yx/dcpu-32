//! Common register ABI for POSIX calls. Only the trap depends on the CPU.
use crate::Message;
use dcpu32_os_abi::SERVER_PID;

pub(crate) fn invoke(op: u32, endpoint: u32, words: Message) -> dcpu32_guest::Reply {
    unsafe { dcpu32_guest::syscall(op, endpoint, words) }
}

/// The high word of the realtime deadline occupies the otherwise unused endpoint.
pub(crate) fn receive_deadlines(
    mut interest: u32, deadline: Option<u64>, deadline_first: bool, realtime: Option<u64>,
) -> (u32, Message) {
    use dcpu32_os_abi::{RECEIVE_DEADLINE, RECEIVE_DEADLINE_FIRST, RECEIVE_REALTIME_DEADLINE};
    if deadline.is_some() {
        interest |= RECEIVE_DEADLINE;
        if deadline_first {
            interest |= RECEIVE_DEADLINE_FIRST;
        }
    }
    let deadline = deadline.unwrap_or(0);
    if realtime.is_some() {
        interest |= RECEIVE_REALTIME_DEADLINE;
    }
    let realtime = realtime.unwrap_or(0);
    let args = [
        interest, deadline as u32, (deadline >> 32) as u32, realtime as u32,
    ];
    let endpoint = (realtime >> 32) as u32;
    (endpoint, args)
}

pub(crate) fn call_words(words: Message) -> Result<Message, u32> {
    let result = call_posix_deferred(1, words);
    #[cfg(target_arch = "dcpu32")]
    let result = crate::pthread::cancellation::checkpoint_io(result);
    result
}

// Callers can restore user-space state before acting on a cancellation reply.
pub(crate) fn call_posix_deferred(grant: u32, words: Message) -> Result<Message, u32> {
    let reply = invoke(grant, SERVER_PID, words);
    crate::protocol::decode_posix_reply(reply.status, reply.words)
}

pub(crate) fn call(words: Message) -> Result<u32, u32> {
    call_words(words).map(|reply| reply[1])
}
