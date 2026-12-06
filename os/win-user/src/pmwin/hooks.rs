extern crate alloc;

use alloc::vec::Vec;
use super::{Message, Thread};

pub const HMQ_CURRENT: u32 = 1;
pub const HK_SENDMSG: i32 = 0;
pub const HK_INPUT: i32 = 1;
pub const HK_MSGFILTER: i32 = 2;
pub const HK_HELP: i32 = 5;
pub const HK_MSGCONTROL: i32 = 8;
pub const HK_DESTROYWINDOW: i32 = 16;
pub const MCHK_MSGINTEREST: i32 = 1;
pub const SMIM_ALL: u32 = 0x0eff;
pub const SMI_NOINTEREST: i32 = 1;
pub const SMI_INTEREST: i32 = 2;
pub const SMI_RESET: i32 = 4;
pub const SMI_AUTODISPATCH: i32 = 8;
pub const HLPM_FRAME: i32 = -1;
pub const HLPM_WINDOW: i32 = -2;
pub const HLPM_MENU: i32 = -3;
pub const MSGF_DIALOGBOX: u32 = 1;
pub const MSGF_MESSAGEBOX: u32 = 2;
pub const MSGF_DDEPOSTMSG: u32 = 3;
pub const MSGF_TRACK: u32 = 8;

/// Native PM callbacks receive their thread context alongside the HAB.
pub type MessageHook = extern "C" fn(&mut Thread<'_>, u32, &mut Message, u32) -> u32;
pub type MessageFilterHook = MessageHook;
pub type HookProcedure = unsafe extern "C" fn();
pub type SendMessageHook = extern "C" fn(&mut Thread<'_>, u32, &mut SendHookMessage, u32);
pub type DestroyWindowHook = extern "C" fn(&mut Thread<'_>, u32, u32, u32);
pub type HelpHook = extern "C" fn(&mut Thread<'_>, u32, i32, u32, u32, Option<&mut super::RectL>) -> u32;
pub type MessageControlHook =
    extern "C" fn(&mut Thread<'_>, u32, i32, u32, *const u8, u32, i32, &mut u32) -> u32;

pub const PM_MODEL_2X: u32 = 1;

#[repr(C)]
pub struct SendHookMessage {
    pub param2: usize,
    pub param1: usize,
    pub id: u32,
    pub window: u32,
    pub model: u32,
}

#[derive(Clone, Copy)]
pub enum MessageHookKind {
    Input,
    Filter,
}

pub(super) struct HookChain<F> {
    last: u64,
    entries: Vec<(u64, F)>,
}

impl<F> Default for HookChain<F> {
    fn default() -> Self {
        Self { last: 0, entries: Vec::new() }
    }
}

impl<F: Copy> HookChain<F> {
    fn install(&mut self, hook: F) -> bool {
        let Some(id) = self.last.checked_add(1) else { return false; };
        if self.entries.try_reserve(1).is_err() { return false; }
        self.last = id;
        self.entries.push((id, hook));
        true
    }

    fn release(&mut self, matches: impl Fn(F) -> bool) -> bool {
        let Some(index) = self.entries.iter().rposition(|&(_, hook)| matches(hook)) else { return false; };
        self.entries.remove(index);
        true
    }

    fn next(&self, upper: u64) -> Option<(u64, F)> {
        let index = self.entries.partition_point(|&(serial, _)| serial <= upper);
        index.checked_sub(1).map(|index| self.entries[index])
    }

    pub(super) fn clear(&mut self) {
        self.entries = Vec::new();
    }
}

impl Thread<'_> {
    fn message_hooks(&mut self, kind: MessageHookKind) -> &mut HookChain<MessageHook> {
        match kind {
            MessageHookKind::Input => &mut self.input_hooks,
            MessageHookKind::Filter => &mut self.message_filters,
        }
    }

    pub fn install_message_hook(&mut self, kind: MessageHookKind, hook: MessageHook) -> bool {
        self.queue != 0 && self.message_hooks(kind).install(hook)
    }

    pub fn release_message_hook(&mut self, kind: MessageHookKind, hook: MessageHook) -> bool {
        self.message_hooks(kind).release(|registered| core::ptr::fn_addr_eq(registered, hook))
    }

    pub fn call_message_filters(&mut self, message: &mut Message, code: u32) -> bool {
        self.call_message_hooks(MessageHookKind::Filter, message, code)
    }

    pub fn install_message_filter(&mut self, hook: MessageFilterHook) -> bool {
        self.install_message_hook(MessageHookKind::Filter, hook)
    }

    pub fn release_message_filter(&mut self, hook: MessageFilterHook) -> bool {
        self.release_message_hook(MessageHookKind::Filter, hook)
    }

    pub fn call_message_hooks(&mut self, kind: MessageHookKind, message: &mut Message, code: u32) -> bool {
        let mut upper = self.message_hooks(kind).last;
        // A callback can change the chain. Retain the original upper serial bound.
        while let Some((serial, hook)) = self.message_hooks(kind).next(upper) {
            if hook(self, self.anchor, message, code) != 0 { return true; }
            upper = serial - 1;
        }
        false
    }

    pub fn install_send_hook(&mut self, hook: SendMessageHook) -> bool {
        self.queue != 0 && self.send_hooks.install(hook)
    }

    pub fn release_send_hook(&mut self, hook: SendMessageHook) -> bool {
        self.send_hooks.release(|registered| core::ptr::fn_addr_eq(registered, hook))
    }

    pub fn has_send_hooks(&self) -> bool {
        !self.send_hooks.entries.is_empty()
    }

    pub fn call_send_hooks(&mut self, message: &mut SendHookMessage, intertask: bool) {
        let mut upper = self.send_hooks.last;
        while let Some((serial, hook)) = self.send_hooks.next(upper) {
            hook(self, self.anchor, message, u32::from(intertask));
            upper = serial - 1;
        }
    }

    pub fn install_destroy_window_hook(&mut self, hook: DestroyWindowHook) -> bool {
        self.queue != 0 && self.destroy_window_hooks.install(hook)
    }

    pub fn release_destroy_window_hook(&mut self, hook: DestroyWindowHook) -> bool {
        self.destroy_window_hooks.release(|registered| core::ptr::fn_addr_eq(registered, hook))
    }

    pub fn call_destroy_window_hooks(&mut self, window: u32) {
        let mut upper = self.destroy_window_hooks.last;
        while let Some((serial, hook)) = self.destroy_window_hooks.next(upper) {
            hook(self, self.anchor, window, 0);
            upper = serial - 1;
        }
    }

    pub fn install_help_hook(&mut self, hook: HelpHook) -> bool {
        self.queue != 0 && self.help_hooks.install(hook)
    }

    pub fn release_help_hook(&mut self, hook: HelpHook) -> bool {
        self.help_hooks.release(|registered| core::ptr::fn_addr_eq(registered, hook))
    }

    pub fn call_help_hooks(
        &mut self, mode: i32, topic: u32, subtopic: u32, mut position: Option<&mut super::RectL>,
    ) -> bool {
        let mut upper = self.help_hooks.last;
        while let Some((serial, hook)) = self.help_hooks.next(upper) {
            if hook(self, self.anchor, mode, topic, subtopic, position.as_deref_mut()) != 0 { return true; }
            upper = serial - 1;
        }
        false
    }

    pub fn install_message_control_hook(&mut self, hook: MessageControlHook) -> bool {
        self.queue != 0 && self.message_control_hooks.install(hook)
    }

    pub fn release_message_control_hook(&mut self, hook: MessageControlHook) -> bool {
        self.message_control_hooks.release(|registered| core::ptr::fn_addr_eq(registered, hook))
    }

    pub fn set_message_interest(&mut self, window: u32, class: u32, control: i32) -> bool {
        let mut upper = self.message_control_hooks.last;
        let mut success = 0;
        while let Some((serial, hook)) = self.message_control_hooks.next(upper) {
            if hook(self, self.anchor, MCHK_MSGINTEREST, window, core::ptr::null(), class, control, &mut success) != 0 {
                return success != 0;
            }
            upper = serial - 1;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    extern "C" fn oldest(_: &mut Thread<'_>, _: u32, message: &mut Message, _: u32) -> u32 {
        message.param1 = message.param1 * 10 + 1;
        0
    }

    extern "C" fn later(_: &mut Thread<'_>, _: u32, message: &mut Message, _: u32) -> u32 {
        message.param1 = message.param1 * 10 + 2;
        1
    }

    extern "C" fn remove_during_call(thread: &mut Thread<'_>, _: u32, message: &mut Message, code: u32) -> u32 {
        assert_eq!(code, MSGF_TRACK);
        assert!(thread.release_message_filter(later));
        assert!(thread.release_message_filter(remove_during_call));
        assert!(thread.install_message_filter(later));
        message.param1 = 3;
        0
    }

    #[test]
    fn newest_filter_can_remove_another_and_install_one_for_the_next_message() {
        let mut queue_storage = [Message::default(); 2];
        let mut thread = Thread::new(&mut queue_storage);
        let anchor = thread.initialize(0);
        let queue = thread.create_queue(anchor, 2);
        assert!(thread.install_message_filter(oldest));
        assert!(thread.install_message_filter(later));
        assert!(thread.install_message_filter(remove_during_call));
        let mut message = Message::default();
        assert!(!thread.call_message_filters(&mut message, MSGF_TRACK));
        assert_eq!(message.param1, 31);
        assert!(thread.call_message_filters(&mut message, MSGF_DIALOGBOX));
        assert_eq!(message.param1, 312);
        assert!(thread.destroy_queue(queue));
        assert_ne!(thread.create_queue(anchor, 2), queue);
        assert!(!thread.call_message_filters(&mut message, MSGF_TRACK));
    }

    #[test]
    fn input_hooks_use_the_requested_removal_mode_and_clear_with_the_queue() {
        use super::super::{PostStamp, PM_NOREMOVE, PM_REMOVE};

        extern "C" fn input(thread: &mut Thread<'_>, _: u32, message: &mut Message, flags: u32) -> u32 {
            if flags == PM_NOREMOVE {
                assert!(thread.release_message_hook(MessageHookKind::Input, input));
                return 1;
            }
            message.id += 1;
            0
        }

        let mut storage = [Message::default(); 2];
        let mut thread = Thread::new(&mut storage);
        let anchor = thread.initialize(0);
        let queue = thread.create_queue(anchor, 2);
        assert!(thread.install_message_filter(later));
        assert!(thread.install_message_hook(MessageHookKind::Input, input));
        assert!(thread.post(queue, 0x480, 15, 0, PostStamp::default()));
        assert_eq!(thread.peek(anchor, 0, 0x480, 0x480, PM_NOREMOVE).unwrap().param1, 15);
        assert!(thread.install_message_hook(MessageHookKind::Input, input));
        assert_eq!(thread.peek(anchor, 0, 0x480, 0x480, PM_REMOVE).unwrap().id, 0x481);
        assert!(thread.destroy_queue(queue));
        let queue = thread.create_queue(anchor, 2);
        assert!(thread.post(queue, 0x480, 15, 0, PostStamp::default()));
        assert_eq!(thread.peek(anchor, 0, 0x480, 0x480, PM_REMOVE).unwrap().id, 0x480);
    }
}
