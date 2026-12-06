use dcpu32_win_user::pmwin::{Message, MessageHook, MessageHookKind, Thread, HK_INPUT, HK_MSGFILTER, HMQ_CURRENT};

use super::owner;

fn local_hook(
    thread: &Thread<'_>, anchor: u32, queue: u32, kind: i32,
    procedure: Option<MessageHook>, module: u32,
) -> Option<(MessageHookKind, MessageHook)> {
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
    match (kind, procedure, module) {
        (HK_INPUT, Some(procedure), 0) => Some((MessageHookKind::Input, procedure)),
        (HK_MSGFILTER, Some(procedure), 0) => Some((MessageHookKind::Filter, procedure)),
        _ => {
            thread.record_error(0x0008_1019, &[c"The hook requires an application message hook procedure."]);
            None
        }
    }
}

pub(super) extern "C" fn set_hook(
    thread: &mut Thread<'_>, anchor: u32, queue: u32, kind: i32,
    procedure: Option<MessageHook>, module: u32,
) -> u32 {
    let Some((kind, procedure)) = local_hook(thread, anchor, queue, kind, procedure, module) else { return 0; };
    u32::from(thread.install_message_hook(kind, procedure))
}

pub(super) extern "C" fn release_hook(
    thread: &mut Thread<'_>, anchor: u32, queue: u32, kind: i32,
    procedure: Option<MessageHook>, module: u32,
) -> u32 {
    let Some((kind, procedure)) = local_hook(thread, anchor, queue, kind, procedure, module) else { return 0; };
    u32::from(thread.release_message_hook(kind, procedure))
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
