use crate::{Message, EIO};

// Message words are immediate integers; no address crosses the boundary.
fn invoke(op: u32, endpoint: u32, words: Message) -> dcpu32_guest::Reply {
    unsafe { dcpu32_guest::syscall(op, endpoint, words) }
}

pub(crate) fn call(words: Message) -> Result<u32, u32> {
    let reply = invoke(1, 2, words);
    if reply.status != 0 {
        Err(EIO)
    } else if reply.words[0] != 0 {
        Err(reply.words[0])
    } else {
        Ok(reply.words[1])
    }
}

pub fn receive() -> Option<(u32, Message)> {
    let reply = invoke(2, 0, [0; 4]);
    (reply.status == 0).then_some((reply.endpoint, reply.words))
}

pub fn reply(caller: u32, words: Message) -> bool {
    invoke(3, caller, words).status == 0
}

pub fn exit(status: i32) -> ! {
    invoke(0, status as u32, [0; 4]);
    loop {
        core::hint::spin_loop()
    }
}
