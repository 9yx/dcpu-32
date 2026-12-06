extern crate alloc;

use alloc::vec::Vec;
use super::{Message, Thread};

pub const HMQ_CURRENT: u32 = 1;
pub const HK_MSGFILTER: i32 = 2;
pub const MSGF_DIALOGBOX: u32 = 1;
pub const MSGF_MESSAGEBOX: u32 = 2;
pub const MSGF_DDEPOSTMSG: u32 = 3;
pub const MSGF_TRACK: u32 = 8;

/// Native PM callbacks receive their thread context alongside the HAB.
pub type MessageFilterHook = extern "C" fn(&mut Thread<'_>, u32, &mut Message, u32) -> u32;

#[derive(Default)]
pub(super) struct MessageFilters {
    last: u64,
    entries: Vec<(u64, MessageFilterHook)>,
}

impl Thread<'_> {
    pub fn install_message_filter(&mut self, hook: MessageFilterHook) -> bool {
        let filters = &mut self.message_filters;
        if self.queue == 0 { return false; }
        let Some(id) = filters.last.checked_add(1) else { return false; };
        if filters.entries.try_reserve(1).is_err() { return false; }
        filters.last = id;
        filters.entries.push((id, hook));
        true
    }

    pub fn release_message_filter(&mut self, hook: MessageFilterHook) -> bool {
        let filters = &mut self.message_filters.entries;
        let Some(index) = filters.iter().rposition(|&(_, registered)| core::ptr::fn_addr_eq(registered, hook))
            else { return false; };
        filters.remove(index);
        true
    }

    pub fn call_message_filters(&mut self, message: &mut Message, code: u32) -> bool {
        let mut next = self.message_filters.last;
        while next != 0 {
            let filters = &self.message_filters.entries;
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
}
