use dcpu32_win_user::pmwin::{DestroyWindowHook, HelpHook, HookProcedure, Message, MessageControlHook,
    MessageHook, MessageHookKind, SendMessageHook, Thread, HK_DESTROYWINDOW, HK_HELP, HK_INPUT,
    HK_MSGCONTROL, HK_MSGFILTER, HK_SENDMSG, HMQ_CURRENT};

use super::owner;

enum LocalHook {
    Message(MessageHookKind, MessageHook),
    Send(SendMessageHook),
    DestroyWindow(DestroyWindowHook),
    Help(HelpHook),
    Control(MessageControlHook),
}

// The exported hook entry points require a callback with the signature
// corresponding to the caller's hook type.
unsafe fn local_hook(
    thread: &Thread<'_>, anchor: u32, queue: u32, kind: i32,
    procedure: Option<HookProcedure>, module: u32,
) -> Option<LocalHook> {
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
        (HK_INPUT | HK_MSGFILTER, Some(procedure), 0) => {
            let kind = if kind == HK_INPUT { MessageHookKind::Input } else { MessageHookKind::Filter };
            Some(LocalHook::Message(kind, unsafe { core::mem::transmute(procedure) }))
        }
        (HK_SENDMSG, Some(procedure), 0) => Some(LocalHook::Send(unsafe { core::mem::transmute(procedure) })),
        (HK_DESTROYWINDOW, Some(procedure), 0) => {
            Some(LocalHook::DestroyWindow(unsafe { core::mem::transmute(procedure) }))
        }
        (HK_HELP, Some(procedure), 0) => Some(LocalHook::Help(unsafe { core::mem::transmute(procedure) })),
        (HK_MSGCONTROL, Some(procedure), 0) => Some(LocalHook::Control(unsafe { core::mem::transmute(procedure) })),
        _ => {
            thread.record_error(0x0008_1019, &[c"The hook requires an application message hook procedure."]);
            None
        }
    }
}

pub(super) unsafe extern "C" fn set_hook(
    thread: &mut Thread<'_>, anchor: u32, queue: u32, kind: i32,
    procedure: Option<HookProcedure>, module: u32,
) -> u32 {
    u32::from(match unsafe { local_hook(thread, anchor, queue, kind, procedure, module) } {
        Some(LocalHook::Message(kind, procedure)) => thread.install_message_hook(kind, procedure),
        Some(LocalHook::Send(procedure)) => thread.install_send_hook(procedure),
        Some(LocalHook::DestroyWindow(procedure)) => thread.install_destroy_window_hook(procedure),
        Some(LocalHook::Help(procedure)) => thread.install_help_hook(procedure),
        Some(LocalHook::Control(procedure)) => thread.install_message_control_hook(procedure),
        None => false,
    })
}

pub(super) unsafe extern "C" fn release_hook(
    thread: &mut Thread<'_>, anchor: u32, queue: u32, kind: i32,
    procedure: Option<HookProcedure>, module: u32,
) -> u32 {
    u32::from(match unsafe { local_hook(thread, anchor, queue, kind, procedure, module) } {
        Some(LocalHook::Message(kind, procedure)) => thread.release_message_hook(kind, procedure),
        Some(LocalHook::Send(procedure)) => thread.release_send_hook(procedure),
        Some(LocalHook::DestroyWindow(procedure)) => thread.release_destroy_window_hook(procedure),
        Some(LocalHook::Help(procedure)) => thread.release_help_hook(procedure),
        Some(LocalHook::Control(procedure)) => thread.release_message_control_hook(procedure),
        None => false,
    })
}

pub(super) extern "C" fn set_msg_interest(thread: &mut Thread<'_>, window: u32, class: u32, control: i32) -> u32 {
    if super::window::is_window(thread, thread.anchor(), window) == 0 {
        thread.record_error(0x0008_1001, &[c"WinSetMsgInterest requires an existing window."]);
        return 0;
    }
    u32::from(thread.set_message_interest(window, class, control))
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
