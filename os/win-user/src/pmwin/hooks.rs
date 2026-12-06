extern crate alloc;

use alloc::vec::Vec;
use super::{Message, Thread};

pub const HMQ_CURRENT: u32 = 1;
pub const HK_INPUT: i32 = 1;
pub const HK_MSGFILTER: i32 = 2;
pub const MSGF_DIALOGBOX: u32 = 1;
pub const MSGF_MESSAGEBOX: u32 = 2;
pub const MSGF_DDEPOSTMSG: u32 = 3;
pub const MSGF_TRACK: u32 = 8;

/// Native PM callbacks receive their thread context alongside the HAB.
pub type MessageHook = extern "C" fn(&mut Thread<'_>, u32, &mut Message, u32) -> u32;
pub type MessageFilterHook = MessageHook;

#[derive(Clone, Copy)]
pub enum MessageHookKind {
    Input,
    Filter,
}

#[derive(Default)]
pub(super) struct MessageFilters {
    last: u64,
    entries: Vec<(u64, MessageHook)>,
}

impl Thread<'_> {
    fn message_hooks(&mut self, kind: MessageHookKind) -> &mut MessageFilters {
        match kind {
            MessageHookKind::Input => &mut self.input_hooks,
            MessageHookKind::Filter => &mut self.message_filters,
        }
    }

    pub fn install_message_hook(&mut self, kind: MessageHookKind, hook: MessageHook) -> bool {
        if self.queue == 0 { return false; }
        let filters = self.message_hooks(kind);
        let Some(id) = filters.last.checked_add(1) else { return false; };
        if filters.entries.try_reserve(1).is_err() { return false; }
        filters.last = id;
        filters.entries.push((id, hook));
        true
    }

    pub fn release_message_hook(&mut self, kind: MessageHookKind, hook: MessageHook) -> bool {
        let filters = &mut self.message_hooks(kind).entries;
        let Some(index) = filters.iter().rposition(|&(_, registered)| core::ptr::fn_addr_eq(registered, hook))
            else { return false; };
        filters.remove(index);
        true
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
        let mut next = self.message_hooks(kind).last;
        while next != 0 {
            let filters = &self.message_hooks(kind).entries;
            let index = filters.partition_point(|&(serial, _)| serial <= next);
            let Some((serial, hook)) = index.checked_sub(1).map(|index| filters[index]) else { break; };
            // Call with no borrow of the chain. Retain the original upper serial
            // bound when a callback changes the chain or destroys its queue.
            if hook(self, self.anchor, message, code) != 0 { return true; }
            next = serial - 1;
        }
        false
    }
}

impl MessageFilters {
    pub(super) fn clear(&mut self) {
        self.entries = Vec::new();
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
