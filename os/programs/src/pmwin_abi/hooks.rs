use dcpu32_win_user::pmwin::{Message, MessageFilterHook, Thread, HK_MSGFILTER, HMQ_CURRENT};

use super::owner;

fn local_hook(
    thread: &Thread<'_>, anchor: u32, queue: u32, kind: i32,
    procedure: Option<MessageFilterHook>, module: u32,
) -> Option<MessageFilterHook> {
    if !thread.valid_anchor(anchor) {
        thread.record_error(0x0008_104a, &[c"The hook requires a valid anchor block."]);
        return None;
    }
    if owner().and_then(|owner| thread.current_queue(owner))
        .is_none_or(|current| queue != HMQ_CURRENT && queue != current)
    {
        thread.record_error(0x0008_1002, &[c"The hook requires the current thread's message queue."]);
        return None;
    }
    if kind != HK_MSGFILTER || module != 0 || procedure.is_none() {
        thread.record_error(0x0008_1019, &[c"The hook requires an application message filter procedure."]);
        return None;
    }
    procedure
}

pub(super) extern "C" fn set_hook(
    thread: &mut Thread<'_>, anchor: u32, queue: u32, kind: i32,
    procedure: Option<MessageFilterHook>, module: u32,
) -> u32 {
    let Some(procedure) = local_hook(thread, anchor, queue, kind, procedure, module) else { return 0; };
    u32::from(thread.install_message_filter(procedure))
}

pub(super) extern "C" fn release_hook(
    thread: &mut Thread<'_>, anchor: u32, queue: u32, kind: i32,
    procedure: Option<MessageFilterHook>, module: u32,
) -> u32 {
    let Some(procedure) = local_hook(thread, anchor, queue, kind, procedure, module) else { return 0; };
    u32::from(thread.release_message_filter(procedure))
}

pub(super) extern "C" fn call_msg_filter(
    thread: &mut Thread<'_>, anchor: u32, message: Option<&mut Message>, code: u32,
) -> u32 {
    let Some(message) = message else { return 0; };
    if !thread.valid_anchor(anchor) || owner().and_then(|owner| thread.descriptor(anchor, owner)).is_none() {
        thread.record_error(0x0008_104a, &[c"The message filter requires a valid anchor block."]);
        return 0;
    }
    u32::from(thread.call_message_filters(message, code))
}
