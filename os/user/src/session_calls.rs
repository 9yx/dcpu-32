use crate::{session_messages::{SessionMessage, USER_MESSAGE_BYTES}, EBADF, EBUSY, EMFILE, EOVERFLOW, EAGAIN, ENOENT, EPERM, ESRCH};

pub const USER_SEND_PATH: &[u8] = b"/dev/usersend";
pub const USER_CALL_BYTES: usize = USER_MESSAGE_BYTES + 4;
pub const USER_VIEWER_SEND_BYTES: usize = USER_MESSAGE_BYTES + 4;
pub const USER_VIEWER_REMOVE_BYTES: usize = 8;
pub const USER_WINDOW_RELEASE_BYTES: usize = 10;
pub const USER_WINDOW_RELEASE: u16 = 1;
pub const USER_REPLY_BYTES: usize = 12;
pub const USER_RESULT_BYTES: usize = USER_REPLY_BYTES - 4;
pub(crate) const USER_SEND_RDEV: u32 = 4;

#[derive(Clone, Copy)]
enum State {
    ArmedClipboard(u32),
    Pending,
    Delivered,
    Answered(u32, i32),
    DispatchLocal,
    Canceled,
}

impl State {
    fn notification(process: u32, message: Option<SessionMessage>, result: i32) -> (SessionMessage, Self) {
        match message {
            Some(message) if message.process == process => (message, Self::DispatchLocal),
            Some(message) => (message, Self::Pending),
            None => (SessionMessage::EMPTY, Self::Answered(0, result)),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum CallResult {
    Returned(u32, i32),
    Local(SessionMessage),
}

#[derive(Clone, Copy)]
struct Invocation {
    token: u32,
    message: SessionMessage,
    state: State,
}

#[derive(Clone, Copy)]
struct Sender {
    process: u32,
    registration: u32,
    invocation: Option<Invocation>,
}

pub(crate) struct SessionCalls {
    senders: [Option<Sender>; 16],
    next: u32,
}

impl SessionCalls {
    pub(crate) const fn new() -> Self {
        Self { senders: [None; 16], next: 1 }
    }

    pub(crate) fn open(&mut self, process: u32, registration: u32) -> Result<u8, u32> {
        let index = self.senders.iter().position(Option::is_none).ok_or(EMFILE)?;
        self.senders[index] = Some(Sender { process, registration, invocation: None });
        Ok(index as u8)
    }

    pub(crate) fn close(&mut self, slot: u8) {
        self.senders[usize::from(slot)] = None;
    }

    pub(crate) fn sender(&self, slot: u8) -> Result<(u32, u32), u32> {
        let sender = self.senders[usize::from(slot)].ok_or(EBADF)?;
        Ok((sender.process, sender.registration))
    }

    pub(crate) fn cancel(&mut self, slot: u8) {
        if let Some(call) = self.senders[usize::from(slot)].as_mut().and_then(|sender| sender.invocation.as_mut()) {
            call.state = State::Canceled;
        }
    }

    pub(crate) fn initiate(&mut self, slot: u8, message: SessionMessage) -> Result<(), u32> {
        self.begin(slot, message, State::Pending)
    }

    pub(crate) fn notify(&mut self, slot: u8, message: Option<SessionMessage>, result: i32) -> Result<(), u32> {
        let (process, _) = self.sender(slot)?;
        let (message, state) = State::notification(process, message, result);
        self.begin(slot, message, state)
    }

    pub(crate) fn begin_window_release(&mut self, slot: u8, registration: u32) -> Result<(), u32> {
        self.notify(slot, None, 0)?;
        self.senders[usize::from(slot)].as_mut().unwrap().registration = registration;
        Ok(())
    }

    pub(crate) fn notify_window_released(&mut self, slot: u8, message: SessionMessage) {
        let sender = self.senders[usize::from(slot)].as_mut().unwrap();
        let call = sender.invocation.as_mut().unwrap();
        (call.message, call.state) = State::notification(sender.process, Some(message), 0);
    }

    pub(crate) fn arm_clipboard_close(&mut self, slot: u8, lease: u32) -> Result<(), u32> {
        if self.senders.iter().flatten().any(|sender| {
            sender.invocation.is_some_and(|call| matches!(call.state, State::ArmedClipboard(id) if id == lease))
        }) {
            return Err(EBUSY);
        }
        self.begin(slot, SessionMessage::EMPTY, State::ArmedClipboard(lease))
    }

    fn begin(&mut self, slot: u8, message: SessionMessage, state: State) -> Result<(), u32> {
        let sender = self.senders[usize::from(slot)].as_mut().ok_or(EBADF)?;
        if sender.invocation.is_some() {
            return Err(EBUSY);
        }
        let token = self.next;
        self.next = token.checked_add(1).ok_or(EOVERFLOW)?;
        sender.invocation = Some(Invocation { token, message, state });
        Ok(())
    }

    pub(crate) fn clipboard_closed(&mut self, lease: u32, message: Option<SessionMessage>) -> bool {
        let Some(sender) = self.senders.iter_mut().flatten().find(|sender| {
            sender.invocation.is_some_and(|call| matches!(call.state, State::ArmedClipboard(id) if id == lease))
        }) else {
            return false;
        };
        let call = sender.invocation.as_mut().unwrap();
        (call.message, call.state) = State::notification(sender.process, message, 0);
        true
    }

    pub(crate) fn pending_bytes(&self, process: u32) -> usize {
        self.pending(process).count() * USER_CALL_BYTES
    }

    fn pending(&self, process: u32) -> impl Iterator<Item = (usize, Invocation)> + '_ {
        self.senders.iter().enumerate().filter_map(move |(index, sender)| {
            let call = sender.as_ref()?.invocation?;
            (call.message.process == process && matches!(call.state, State::Pending)).then_some((index, call))
        })
    }

    pub(crate) fn receive(&mut self, process: u32) -> Result<(u32, SessionMessage), u32> {
        let (index, call) = self.pending(process).min_by_key(|(_, call)| call.token).ok_or(EAGAIN)?;
        self.senders[index].as_mut().unwrap().invocation.as_mut().unwrap().state = State::Delivered;
        Ok((call.token, call.message))
    }

    pub(crate) fn reply(&mut self, process: u32, token: u32, errno: u32, value: i32) -> Result<(), u32> {
        let call = self.senders.iter_mut().flatten().filter_map(|sender| sender.invocation.as_mut())
            .find(|call| call.token == token).ok_or(ENOENT)?;
        if call.message.process != process {
            return Err(EPERM);
        }
        match call.state {
            State::Pending | State::ArmedClipboard(_) => Err(EPERM),
            State::Answered(..) | State::DispatchLocal => Err(EBUSY),
            State::Canceled => Err(ENOENT),
            State::Delivered => {
                call.state = State::Answered(errno, value);
                Ok(())
            }
        }
    }

    pub(crate) fn result_size(&self, slot: u8) -> usize {
        match self.senders[usize::from(slot)].and_then(|sender| sender.invocation).map(|call| call.state) {
            Some(State::ArmedClipboard(_) | State::Answered(..) | State::Canceled) => USER_RESULT_BYTES,
            Some(State::DispatchLocal) => USER_MESSAGE_BYTES,
            _ => 0,
        }
    }

    pub(crate) fn result(&mut self, slot: u8) -> Result<CallResult, u32> {
        let call = self.senders[usize::from(slot)].as_mut().ok_or(EBADF)?.invocation.as_mut().ok_or(EAGAIN)?;
        match call.state {
            State::ArmedClipboard(_) => {
                // POSIX close returned while another descriptor still owns the fid.
                call.state = State::Answered(0, 0);
                Ok(CallResult::Returned(0, 0))
            }
            State::Answered(errno, value) => Ok(CallResult::Returned(errno, value)),
            State::DispatchLocal => Ok(CallResult::Local(call.message)),
            State::Canceled => Ok(CallResult::Returned(EBADF, 0)),
            _ => Err(EAGAIN),
        }
    }

    pub(crate) fn remove_window(&mut self, window: u32) {
        for call in self.senders.iter_mut().flatten().filter_map(|sender| sender.invocation.as_mut()) {
            if call.message.window == window && matches!(call.state, State::Pending) {
                call.state = State::Answered(ENOENT, 0);
            }
        }
    }

    pub(crate) fn reset_process(&mut self, process: u32) {
        for sender in self.senders.iter_mut().flatten() {
            if sender.process == process {
                sender.invocation = None;
            } else if let Some(call) = sender.invocation.as_mut() {
                if call.message.process == process && matches!(call.state, State::Pending | State::Delivered) {
                    call.state = State::Answered(ESRCH, 0);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_receiving_process_can_answer_a_delivered_call() {
        let mut calls = SessionCalls::new();
        let slot = calls.open(10, 4).unwrap();
        let message = SessionMessage { process: 20, window: 7, id: 0x400, wparam: 0, lparam: 0 };
        calls.initiate(slot, message).unwrap();
        assert_eq!(calls.result(slot), Err(EAGAIN));
        assert_eq!(calls.reply(20, 1, 0, 5), Err(EPERM));
        let (token, request) = calls.receive(20).unwrap();
        assert_eq!(request, message);
        assert_eq!(calls.reply(30, token, 0, 6), Err(EPERM));
        calls.remove_window(message.window);
        assert_eq!(calls.reply(20, token, 0, -49), Ok(()));
        assert_eq!(calls.reply(20, token, 0, 49), Err(EBUSY));
        calls.reset_process(20);
        assert_eq!(calls.result(slot), Ok(CallResult::Returned(0, -49)));

        calls.close(slot);
        let slot = calls.open(10, 4).unwrap();
        calls.initiate(slot, message).unwrap();
        calls.remove_window(message.window);
        assert_eq!(calls.receive(20), Err(EAGAIN));
        assert_eq!(calls.result(slot), Ok(CallResult::Returned(ENOENT, 0)));

        calls.close(slot);
        let slot = calls.open(10, 4).unwrap();
        calls.initiate(slot, message).unwrap();
        let (token, _) = calls.receive(20).unwrap();
        calls.close(slot);
        assert_eq!(calls.reply(20, token, 0, 1), Err(ENOENT));
    }
}
