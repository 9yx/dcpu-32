//! Bind native PMWIN calls to the presentation thread implementation.

use dcpu32_win_user::pmwin::{Message, PostStamp, QueueApi, Thread};
use dcpu32_win_user::Point;

pub(super) static QUEUE_API: QueueApi = QueueApi {
    initialize, terminate, create, destroy, post, peek, query_pos, query_time,
};

extern "C" fn initialize(thread: &mut Thread<'_>, options: u32) -> u32 {
    thread.initialize(options)
}

extern "C" fn terminate(thread: &mut Thread<'_>, anchor: u32) -> u32 {
    u32::from(thread.terminate(anchor))
}

extern "C" fn create(thread: &mut Thread<'_>, anchor: u32, count: i32) -> u32 {
    thread.create_queue(anchor, count)
}

extern "C" fn destroy(thread: &mut Thread<'_>, queue: u32) -> u32 {
    u32::from(thread.destroy_queue(queue))
}

extern "C" fn post(thread: &mut Thread<'_>, queue: u32, id: u16, param1: u32, param2: u32, stamp: &PostStamp) -> u32 {
    u32::from(thread.post(queue, id, param1, param2, *stamp))
}

extern "C" fn peek(
    thread: &mut Thread<'_>, anchor: u32, output: Option<&mut Message>,
    window: u32, first: u16, last: u16, flags: u32,
) -> u32 {
    let Some(output) = output else { return 0 };
    let Some(message) = thread.peek(anchor, window, first, last, flags) else { return 0 };
    *output = message;
    1
}

extern "C" fn query_pos(thread: &Thread<'_>, anchor: u32, output: Option<&mut Point>) -> u32 {
    let (Some(stamp), Some(output)) = (thread.last_message(anchor), output) else {
        return 0;
    };
    *output = Point::new(stamp.x, stamp.y);
    1
}

extern "C" fn query_time(thread: &Thread<'_>, anchor: u32) -> u32 {
    thread.last_message(anchor).map_or(0, |stamp| stamp.time)
}
