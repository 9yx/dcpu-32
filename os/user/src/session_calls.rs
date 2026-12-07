use crate::{clipboard::{WM_ASKCBFORMATNAME, WM_PAINTCLIPBOARD}, session_messages::{SessionMessage, USER_MESSAGE_BYTES}, EBADF, EBUSY, EINVAL, EIO, EMFILE, ENOSPC, EOVERFLOW, EAGAIN, ENOENT, EPERM, ESRCH};

pub const USER_SEND_PATH: &[u8] = b"/dev/usersend";
pub const USER_CALL_BYTES: usize = USER_MESSAGE_BYTES + 4;
pub const USER_VIEWER_SEND_BYTES: usize = USER_MESSAGE_BYTES + 4;
pub const USER_VIEWER_REMOVE_BYTES: usize = 8;
pub const USER_CLIPBOARD_SCROLL_BYTES: usize = 12;
pub const USER_CLIPBOARD_RECT_BYTES: usize = USER_WINDOW_RECT_BYTES;
pub const USER_CLIPBOARD_SIZE_BYTES: usize = USER_CLIPBOARD_SCROLL_BYTES + USER_CLIPBOARD_RECT_BYTES;
pub const USER_CLIPBOARD_NAME_MAX: usize = 256;
pub const USER_SET_WINDOW_TEXT: u32 = 0x000c;
pub const USER_GET_WINDOW_TEXT: u32 = 0x000d;
pub const USER_GET_WINDOW_TEXT_LENGTH: u32 = 0x000e;
/// Scalar WM_SETREDRAW request to a remote EDIT control.
pub const USER_SET_EDIT_REDRAW: u32 = 0x000b;
/// Scalar WM_HSCROLL request to a remote EDIT control.
pub const USER_SCROLL_EDIT: u32 = 0x0114;
/// Scalar WM_VSCROLL request to a remote multiline EDIT or LISTBOX control.
pub const USER_SCROLL_EDIT_VERTICAL: u32 = 0x0115;
pub const USER_SET_WINDOW_TEXT_PREFIX: [u8; 4] = [0; 4];
/// Server notification to recover an owner when the dialog process exits.
pub const USER_RECOVER_DIALOG_OWNER: u32 = 0x03f0;
/// Ask the server whether the published target descends from the PID/ID in lParam/wParam.
pub const USER_QUERY_SESSION_ANCESTOR: u32 = 0x03ef;
/// Next foreign structural child of the target following the ID in wParam.
pub const USER_QUERY_FOREIGN_CHILD: u32 = 0x03ee;
/// A foreign structural parent disappeared. Delivered by the server with a zero token.
pub const USER_DESTROY_ORPHANED_CHILD: u32 = 0x03ed;
/// A foreign structural parent's client bounds have changed.
pub const USER_PARENT_CLIENT_CHANGED: u32 = 0x03ec;
pub const USER_QUERY_EDIT_RECT: u32 = 0x03eb;
pub const USER_SET_EDIT_RECT: u32 = 0x03ea;
pub const USER_REPLACE_EDIT_SELECTION: u32 = 0x03e9;
/// Read one EDIT display row. wParam is the wire capacity including NUL, lParam is the row index.
pub const USER_GET_EDIT_LINE: u32 = 0x03e8;
pub const USER_GET_EDIT_SELECTION: u32 = 0x03e7;
pub const USER_SET_EDIT_SELECTION: u32 = 0x03e6;
/// Read a LISTBOX item. wParam is the wire capacity including NUL, lParam is the item index.
pub const USER_GET_LISTBOX_TEXT: u32 = 0x03e5;
/// Search a LISTBOX prefix. wParam is its byte length, lParam is the starting item or -1.
pub const USER_SELECT_LISTBOX_STRING: u32 = 0x03e4;
/// Add a LISTBOX item using the owner's sort style. wParam is its byte length.
pub const USER_ADD_LISTBOX_STRING: u32 = 0x03e3;
/// Insert a LISTBOX item. wParam is its byte length, lParam is the index or -1 to append.
pub const USER_INSERT_LISTBOX_STRING: u32 = 0x03e2;
/// Refresh an owner-local window tree without consuming its client paint.
pub const USER_REFRESH_WINDOW_TREE: u32 = 0x03e1;
/// Find the next foreign refresh root after the session window ID in wParam.
pub const USER_QUERY_REFRESH_ROOT: u32 = 0x03e0;
/// Apply one optional screen-space damage rectangle and report whether to visit children.
pub const USER_UPDATE_WINDOW: u32 = 0x03df;
pub const USER_POPUP_OWNER_OPENED: u32 = 0x03de;
pub const USER_POPUP_OWNER_CLOSED: u32 = 0x03dd;
pub const USER_SIZE_BOX_COMMAND: u32 = 0x03dc;
pub const USER_UPDATE_VALIDATE: u32 = 1;
pub const USER_UPDATE_FRAME: u32 = 2;
pub const USER_UPDATE_ERASE: u32 = 4;
pub const USER_UPDATE_FLAGS: u32 = USER_UPDATE_VALIDATE | USER_UPDATE_FRAME | USER_UPDATE_ERASE;
pub(crate) const USER_EDIT_SELECTION_BYTES: usize = core::mem::size_of::<[u32; 2]>();
pub const USER_CLIENT_BOUNDS_UPDATE: u8 = 1;
pub const USER_CHILD_POINTER_BOUNDS_UPDATE: u8 = 2;
pub const USER_CHILD_RAISE: u8 = 3;
pub const USER_BASE_COVERAGE: u8 = 4;
pub const USER_BASE_COVERAGE_LIMIT: usize = 64;
pub const USER_POINTER_REPLY: u8 = 5;
pub const USER_POPUP_OWNER_UPDATE: u8 = 6;
pub const USER_POPUP_OWNER_VISIBILITY: u8 = 7;
pub const USER_WINDOW_RELATION_UPDATE: u8 = 8;
pub const USER_CLIENT_BOUNDS_RECORD_BYTES: usize = 20;
/// Reply header marker for reserving recovery before the owner disables its window.
pub const USER_PREPARE_DIALOG_OWNER: u32 = u32::MAX;
/// Capture and disable the remote owner of a modal dialog.
pub const USER_SUSPEND_DIALOG_OWNER: u32 = 0x03f1;
/// Restore the remote owner's prior input state.
pub const USER_RESTORE_DIALOG_OWNER: u32 = 0x03f2;
/// A point query scoped to the target window's tree.
pub const USER_QUERY_WINDOW_AT_POINT: u32 = 0x03f3;
pub const USER_QUERY_CHILDREN: u32 = 0x03f4;
pub const USER_CHILD_SLOTS: usize = 16;
/// Session-only window mutation, reserved below the application message range.
pub const USER_ENABLE_WINDOW: u32 = 0x03f5;
/// Session-only window queries, reserved below the application message range.
pub const USER_GET_CLASS_NAME: u32 = 0x03f6;
pub const USER_CLIENT_TO_SCREEN: u32 = 0x03f7;
pub const USER_SCREEN_TO_CLIENT: u32 = 0x03f8;
pub const USER_QUERY_WINDOW_RECT: u32 = 0x03f9;
pub const USER_QUERY_CLIENT_RECT: u32 = 0x03fa;
pub const USER_CLIENT_RECT_SCREEN: u32 = 1;
pub const USER_QUERY_WINDOW_CHILD: u32 = 0x03fb;
pub const USER_QUERY_WINDOW_PARENT: u32 = 0x03fc;
/// Request both the process and window ID instead of the legacy local ID.
pub const USER_PARENT_IDENTITY: u32 = 1;
pub const USER_QUERY_WINDOW_EXISTS: u32 = 0x03fd;
pub const USER_QUERY_WINDOW_ENABLED: u32 = 0x03fe;
pub const USER_QUERY_WINDOW_VISIBILITY: u32 = 0x03ff;
pub const USER_WINDOW_RECT_BYTES: usize = 16;
pub(crate) const USER_WINDOW_POINT_BYTES: usize = 8;
/// Capacity including the terminating NUL for the window text file protocol.
pub const USER_WINDOW_TEXT_BYTES: usize = 513;
pub const USER_CLIPBOARD_PAINT_MAX: usize = 64 * 1024;
pub const USER_CLIPBOARD_PAINT_RESULT_BYTES: usize = USER_RESULT_BYTES + 4;
pub const USER_WINDOW_RELEASE_BYTES: usize = 10;
pub const USER_MODAL_WINDOW_RELEASE_BYTES: usize = USER_WINDOW_RELEASE_BYTES + 8;
pub const USER_WINDOW_RELEASE: u16 = 1;
pub const USER_REPLY_BYTES: usize = 12;
pub const USER_RESULT_BYTES: usize = USER_REPLY_BYTES - 4;

pub(crate) const CALL_SLOTS: usize = 16;

fn returns_text(id: u32) -> bool {
    matches!(id, WM_ASKCBFORMATNAME | USER_GET_WINDOW_TEXT | USER_GET_CLASS_NAME | USER_GET_EDIT_LINE | USER_GET_LISTBOX_TEXT)
}

fn fixed_reply_len(message: SessionMessage) -> Option<usize> {
    match message.id {
        USER_SUSPEND_DIALOG_OWNER => Some(12),
        USER_QUERY_WINDOW_PARENT if message.wparam == USER_PARENT_IDENTITY => Some(8),
        USER_QUERY_CHILDREN => Some(USER_CHILD_SLOTS * 4),
        USER_CLIENT_TO_SCREEN | USER_SCREEN_TO_CLIENT => Some(USER_WINDOW_POINT_BYTES),
        USER_GET_EDIT_SELECTION => Some(USER_EDIT_SELECTION_BYTES),
        USER_QUERY_WINDOW_RECT | USER_QUERY_CLIENT_RECT | USER_QUERY_EDIT_RECT => Some(USER_WINDOW_RECT_BYTES),
        _ => None,
    }
}

#[derive(Clone, Copy)]
pub(crate) enum PmLockRequest {
    Update(u32),
    VisibleRegions(bool),
    WaitForVisibleRegions,
}

#[derive(Clone, Copy)]
enum State {
    ArmedClipboard(u32),
    PmLock(PmLockRequest),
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
    Local(CallMessage),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct CallMessage {
    header: SessionMessage,
    rectangle: Option<[u8; USER_CLIPBOARD_RECT_BYTES]>,
    text_len: usize,
}

impl From<SessionMessage> for CallMessage {
    fn from(header: SessionMessage) -> Self {
        Self { header, rectangle: None, text_len: 0 }
    }
}

impl CallMessage {
    fn len(self) -> usize {
        USER_MESSAGE_BYTES + self.rectangle.as_ref().map_or(0, |rect| rect.len())
    }

    pub(crate) fn write(self, output: &mut [u8]) -> usize {
        output[..USER_MESSAGE_BYTES].copy_from_slice(&self.header.to_bytes());
        if let Some(rect) = self.rectangle {
            output[USER_MESSAGE_BYTES..self.len()].copy_from_slice(&rect);
        }
        self.len()
    }
}

#[derive(Clone, Copy)]
struct Invocation {
    token: u32,
    message: CallMessage,
    state: State,
    pm: Option<PmRoute>,
    payload_length: usize,
    paint_capacity: usize,
    paint: Option<PaintUpload>,
}

#[derive(Clone, Copy)]
struct PmRoute {
    source: u32,
    target: u32,
}

#[derive(Clone, Copy)]
struct PaintUpload {
    start: usize,
    length: usize,
    received: usize,
}

#[derive(Clone, Copy)]
struct Sender {
    process: u32,
    registration: u32,
    invocation: Option<Invocation>,
}

pub(crate) struct SessionCalls<'a> {
    senders: [Option<Sender>; CALL_SLOTS],
    payloads: [[u8; USER_WINDOW_TEXT_BYTES]; CALL_SLOTS],
    paint_storage: Option<&'a mut [u8]>,
    next: u32,
}

impl<'a> SessionCalls<'a> {
    pub(crate) const fn new() -> Self {
        Self { senders: [None; CALL_SLOTS], payloads: [[0; USER_WINDOW_TEXT_BYTES]; CALL_SLOTS], paint_storage: None, next: 1 }
    }

    pub(crate) const fn with_paint_storage(mut self, storage: &'a mut [u8]) -> Self {
        self.paint_storage = Some(storage);
        self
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

    pub(crate) fn dialog_suspend(&self, slot: u8) -> Option<(u32, u32, SessionMessage)> {
        let sender = self.senders[usize::from(slot)]?;
        let call = sender.invocation?;
        let target = call.message.header;
        (target.id == USER_SUSPEND_DIALOG_OWNER).then_some((sender.process, call.token, target))
    }

    pub(crate) fn cancel(&mut self, slot: u8) {
        if let Some(call) = self.senders[usize::from(slot)].as_mut().and_then(|sender| sender.invocation.as_mut()) {
            call.state = State::Canceled;
        }
    }

    pub(crate) fn initiate(&mut self, slot: u8, message: SessionMessage) -> Result<(), u32> {
        self.begin(slot, message.into(), State::Pending)
    }

    pub(crate) fn initiate_rectangle(
        &mut self, slot: u8, header: SessionMessage, rectangle: [u8; USER_WINDOW_RECT_BYTES],
    ) -> Result<(), u32> {
        self.begin(slot, CallMessage { rectangle: Some(rectangle), ..header.into() }, State::Pending)
    }

    pub(crate) fn initiate_text(&mut self, slot: u8, message: SessionMessage, text: &[u8]) -> Result<(), u32> {
        let valid_operation = match message.id {
            USER_SELECT_LISTBOX_STRING | USER_INSERT_LISTBOX_STRING => true,
            USER_SET_WINDOW_TEXT | USER_REPLACE_EDIT_SELECTION | USER_ADD_LISTBOX_STRING => message.lparam == 0,
            _ => false,
        };
        if !valid_operation
            || text.len() != message.wparam as usize || text.len() >= USER_WINDOW_TEXT_BYTES
            || text.contains(&0)
        {
            return Err(EINVAL);
        }
        self.begin(slot, CallMessage { text_len: text.len(), ..message.into() }, State::Pending)?;
        self.payloads[usize::from(slot)][..text.len()].copy_from_slice(text);
        Ok(())
    }

    pub(crate) fn notify(&mut self, slot: u8, message: Option<SessionMessage>, result: i32) -> Result<(), u32> {
        let (process, _) = self.sender(slot)?;
        let (message, state) = State::notification(process, message, result);
        self.begin(slot, message.into(), state)
    }

    pub(crate) fn consume_immediate_result(&mut self, slot: u8) -> Result<(), u32> {
        let sender = self.senders[usize::from(slot)].as_mut().ok_or(EBADF)?;
        if !sender.invocation.is_some_and(|call| matches!(call.state, State::Answered(..))) {
            return Err(EAGAIN);
        }
        sender.invocation = None;
        Ok(())
    }

    pub(crate) fn replace_local_result(&mut self, slot: u8, value: i32) -> Result<(), u32> {
        let call = self.senders[usize::from(slot)].as_mut().and_then(|sender| sender.invocation.as_mut()).ok_or(EBADF)?;
        let State::Answered(0, result) = &mut call.state else { return Err(EINVAL); };
        *result = value;
        Ok(())
    }

    pub(crate) fn answer_words<const N: usize>(
        &mut self, slot: u8, message: SessionMessage, words: [u32; N],
    ) -> Result<(), u32> {
        let index = usize::from(slot);
        let size = core::mem::size_of_val(&words);
        if size > self.payloads[index].len() { return Err(EINVAL); }
        self.begin(slot, message.into(), State::Answered(0, 0))?;
        let payload = &mut self.payloads[index][..size];
        for (field, word) in payload.chunks_exact_mut(4).zip(words) {
            field.copy_from_slice(&word.to_le_bytes());
        }
        self.senders[index].as_mut().unwrap().invocation.as_mut().unwrap().payload_length = payload.len();
        Ok(())
    }

    pub(crate) fn notify_rectangle(
        &mut self, slot: u8, header: SessionMessage, rectangle: [u8; USER_CLIPBOARD_RECT_BYTES],
    ) -> Result<(), u32> {
        let (process, _) = self.sender(slot)?;
        let (_, state) = State::notification(process, Some(header), 0);
        self.begin(slot, CallMessage { rectangle: Some(rectangle), ..header.into() }, state)
    }

    pub(crate) fn initiate_paint(
        &mut self, slot: u8, header: SessionMessage, rectangle: [u8; USER_CLIPBOARD_RECT_BYTES], capacity: usize,
    ) -> Result<(), u32> {
        if self.paint_storage.is_none() {
            return Err(ENOSPC);
        }
        self.initiate_rectangle(slot, header, rectangle)?;
        self.senders[usize::from(slot)].as_mut().unwrap().invocation.as_mut().unwrap().paint_capacity = capacity;
        Ok(())
    }

    pub(crate) fn begin_window_release(&mut self, slot: u8, registration: u32) -> Result<(), u32> {
        self.notify(slot, None, 0)?;
        self.senders[usize::from(slot)].as_mut().unwrap().registration = registration;
        Ok(())
    }

    pub(crate) fn notify_window_released(&mut self, slot: u8, message: SessionMessage) {
        let sender = self.senders[usize::from(slot)].as_mut().unwrap();
        let call = sender.invocation.as_mut().unwrap();
        let (message, state) = State::notification(sender.process, Some(message), 0);
        (call.message, call.state) = (message.into(), state);
    }

    pub(crate) fn arm_clipboard_close(&mut self, slot: u8, lease: u32) -> Result<(), u32> {
        if self.senders.iter().flatten().any(|sender| {
            sender.invocation.is_some_and(|call| matches!(call.state, State::ArmedClipboard(id) if id == lease))
        }) {
            return Err(EBUSY);
        }
        self.begin(slot, SessionMessage::EMPTY.into(), State::ArmedClipboard(lease))
    }

    pub(crate) fn arm_pm_clipboard_close(&mut self, slot: u8, lease: u32, source: u32) -> Result<(), u32> {
        self.arm_clipboard_close(slot, lease)?;
        self.senders[usize::from(slot)].as_mut().unwrap().invocation.as_mut().unwrap().pm =
            Some(PmRoute { source, target: 0 });
        Ok(())
    }

    fn begin(&mut self, slot: u8, message: CallMessage, state: State) -> Result<(), u32> {
        let sender = self.senders[usize::from(slot)].as_mut().ok_or(EBADF)?;
        if sender.invocation.is_some() {
            return Err(EBUSY);
        }
        let token = self.next;
        self.next = token.checked_add(1).ok_or(EOVERFLOW)?;
        sender.invocation = Some(Invocation { token, message, state, pm: None, payload_length: 0, paint_capacity: 0, paint: None });
        Ok(())
    }

    pub(crate) fn initiate_pm(&mut self, slot: u8, source: u32, target: u32, message: SessionMessage) -> Result<(), u32> {
        self.initiate(slot, message)?;
        self.senders[usize::from(slot)].as_mut().unwrap().invocation.as_mut().unwrap().pm =
            Some(PmRoute { source, target });
        Ok(())
    }

    pub(crate) fn initiate_pm_rect(
        &mut self, slot: u8, source: u32, target: u32, message: SessionMessage, rect: [u8; USER_WINDOW_RECT_BYTES],
    ) -> Result<(), u32> {
        self.initiate_pm_payload(slot, source, target, message, &rect)
    }

    pub(crate) fn initiate_pm_payload(
        &mut self, slot: u8, source: u32, target: u32, message: SessionMessage, payload: &[u8],
    ) -> Result<(), u32> {
        if payload.len() > USER_WINDOW_TEXT_BYTES { return Err(EINVAL); }
        self.initiate_pm(slot, source, target, message)?;
        let index = usize::from(slot);
        self.payloads[index][..payload.len()].copy_from_slice(payload);
        self.senders[index].as_mut().unwrap().invocation.as_mut().unwrap().payload_length = payload.len();
        Ok(())
    }

    pub(crate) fn pm_rect(&self, queue: u32, token: u32, message: u32) -> Result<[u8; USER_WINDOW_RECT_BYTES], u32> {
        self.pm_payload(queue, token, message)
    }

    pub(crate) fn pm_payload_argument(&self, queue: u32, token: u32, message: u32) -> Result<u32, u32> {
        let slot = self.pm_delivered_slot(queue, token, message)?;
        let call = self.senders[slot].as_ref().unwrap().invocation.unwrap();
        Ok(call.message.header.wparam)
    }

    pub(crate) fn pm_payload<const N: usize>(&self, queue: u32, token: u32, message: u32) -> Result<[u8; N], u32> {
        let slot = self.pm_delivered_slot(queue, token, message)?;
        let call = self.senders[slot].as_ref().unwrap().invocation.unwrap();
        if call.payload_length != N { return Err(EINVAL); }
        Ok(self.payloads[slot][..N].try_into().unwrap())
    }

    pub(crate) fn reply_pm_rect(
        &mut self, queue: u32, token: u32, message: u32, result: i32, rect: [u8; USER_WINDOW_RECT_BYTES],
    ) -> Result<(), u32> {
        self.reply_pm_payload(queue, token, message, result, &rect)
    }

    pub(crate) fn reply_pm_payload(
        &mut self, queue: u32, token: u32, message: u32, result: i32, payload: &[u8],
    ) -> Result<(), u32> {
        if payload.len() > USER_WINDOW_TEXT_BYTES { return Err(EINVAL); }
        let slot = self.pm_delivered_slot(queue, token, message)?;
        self.reply_pm(queue, token, result)?;
        self.payloads[slot][..payload.len()].copy_from_slice(payload);
        self.senders[slot].as_mut().unwrap().invocation.as_mut().unwrap().payload_length = payload.len();
        Ok(())
    }

    fn pending_pm(&self, queue: u32) -> impl Iterator<Item = (usize, Invocation)> + '_ {
        self.senders.iter().enumerate().filter_map(move |(index, sender)| {
            let call = sender.as_ref()?.invocation?;
            (call.pm?.target == queue && matches!(call.state, State::Pending)).then_some((index, call))
        })
    }

    pub(crate) fn begin_pm_lock(&mut self, slot: u8, source: u32, request: PmLockRequest) -> Result<(), u32> {
        self.begin(slot, SessionMessage::EMPTY.into(), State::PmLock(request))?;
        self.senders[usize::from(slot)].as_mut().unwrap().invocation.as_mut().unwrap().pm =
            Some(PmRoute { source, target: 0 });
        Ok(())
    }

    pub(crate) fn pending_pm_lock(&self, slot: u8) -> Option<(u32, u32, PmLockRequest)> {
        let sender = self.senders[usize::from(slot)]?;
        let call = sender.invocation?;
        let State::PmLock(request) = call.state else { return None; };
        Some((sender.process, call.pm?.source, request))
    }

    pub(crate) fn finish_pm_lock(&mut self, slot: u8, result: Result<(), u32>) {
        let call = self.senders[usize::from(slot)].as_mut().unwrap().invocation.as_mut().unwrap();
        call.state = match result {
            Ok(()) => State::Answered(0, 1),
            Err(error) => State::Answered(error, 0),
        };
    }

    pub(crate) fn pm_call_pending(&self, queue: u32) -> bool {
        self.pending_pm(queue).next().is_some()
    }

    pub(crate) fn newest_pending_pm(&self, queue: u32) -> u32 {
        self.pending_pm(queue).map(|(_, call)| call.token).max().unwrap_or_default()
    }

    pub(crate) fn receive_pm(&mut self, queue: u32) -> Result<(u32, SessionMessage), u32> {
        let (index, call) = self.pending_pm(queue).min_by_key(|(_, call)| call.token).ok_or(EAGAIN)?;
        self.senders[index].as_mut().unwrap().invocation.as_mut().unwrap().state = State::Delivered;
        Ok((call.token, call.message.header))
    }

    pub(crate) fn pm_delivered_slot(&self, queue: u32, token: u32, message: u32) -> Result<usize, u32> {
        let (index, call) = self.senders.iter().enumerate().find_map(|(index, sender)| {
            let call = sender.as_ref()?.invocation?;
            (call.token == token && call.message.header.id == message).then_some((index, call))
        }).ok_or(ENOENT)?;
        if call.pm.is_none_or(|route| route.target != queue) || !matches!(call.state, State::Delivered) {
            return Err(EPERM);
        }
        Ok(index)
    }

    pub(crate) fn reply_pm(&mut self, queue: u32, token: u32, result: i32) -> Result<(), u32> {
        let call = self.senders.iter_mut().flatten().filter_map(|sender| sender.invocation.as_mut())
            .find(|call| call.token == token && call.pm.is_some()).ok_or(ENOENT)?;
        if call.pm.is_none_or(|route| route.target != queue) { return Err(EPERM); }
        if !matches!(call.state, State::Delivered) { return Err(ENOENT); }
        call.state = State::Answered(0, result);
        Ok(())
    }

    pub(crate) fn close_pm_queue(&mut self, queue: u32) {
        for call in self.senders.iter_mut().flatten().filter_map(|sender| sender.invocation.as_mut()) {
            let Some(route) = call.pm else { continue; };
            if route.source == queue || route.target == queue && matches!(call.state, State::Pending | State::Delivered) {
                call.state = State::Answered(ENOENT, 0);
            }
        }
    }

    pub(crate) fn pm_clipboard_closed(&mut self, lease: u32, viewer: Option<(u32, SessionMessage)>) -> bool {
        let call = self.senders.iter_mut().flatten().filter_map(|sender| sender.invocation.as_mut())
            .find(|call| call.pm.is_some() && matches!(call.state, State::ArmedClipboard(id) if id == lease));
        let Some(call) = call else { return false; };
        if let Some((target, message)) = viewer {
            call.pm.as_mut().unwrap().target = target;
            call.message = message.into();
            call.state = State::Pending;
        } else {
            call.state = State::Answered(0, 0);
        }
        true
    }

    pub(crate) fn clipboard_closed(&mut self, lease: u32, message: Option<SessionMessage>) -> bool {
        let Some(sender) = self.senders.iter_mut().flatten().find(|sender| {
            sender.invocation.is_some_and(|call| call.pm.is_none() && matches!(call.state, State::ArmedClipboard(id) if id == lease))
        }) else {
            return false;
        };
        let call = sender.invocation.as_mut().unwrap();
        let (message, state) = State::notification(sender.process, message, 0);
        (call.message, call.state) = (message.into(), state);
        true
    }

    pub(crate) fn pending_bytes(&self, process: u32) -> usize {
        self.pending(process).map(|(_, call)| 4 + call.message.len() + call.message.text_len).sum()
    }

    fn pending(&self, process: u32) -> impl Iterator<Item = (usize, Invocation)> + '_ {
        self.senders.iter().enumerate().filter_map(move |(index, sender)| {
            let call = sender.as_ref()?.invocation?;
            (call.pm.is_none() && call.message.header.process == process && matches!(call.state, State::Pending))
                .then_some((index, call))
        })
    }

    pub(crate) fn receive(&mut self, process: u32, capacity: usize) -> Result<(u32, CallMessage, &[u8]), u32> {
        let (index, call) = self.pending(process).min_by_key(|(_, call)| call.token).ok_or(EAGAIN)?;
        let text_len = call.message.text_len;
        if capacity < 4 + call.message.len() + text_len {
            return Err(EINVAL);
        }
        self.senders[index].as_mut().unwrap().invocation.as_mut().unwrap().state = State::Delivered;
        Ok((call.token, call.message, &self.payloads[index][..text_len]))
    }

    pub(crate) fn reply(&mut self, process: u32, token: u32, errno: u32, value: i32) -> Result<(), u32> {
        let index = self.receiving_slot(process, token)?;
        let call = self.senders[index].as_mut().unwrap().invocation.as_mut().unwrap();
        call.state = if errno == 0 && (fixed_reply_len(call.message.header).is_some()
            || call.paint.is_some_and(|p| p.received != p.length)) {
            State::Answered(EIO, 0)
        } else {
            State::Answered(errno, value)
        };
        Ok(())
    }

    pub(crate) fn write_payload(&mut self, process: u32, token: u32, payload: &[u8]) -> Result<(), u32> {
        let index = self.receiving_slot(process, token)?;
        let call = self.senders[index].as_mut().unwrap().invocation.as_mut().unwrap();
        let id = call.message.header.id;
        let fixed_len = fixed_reply_len(call.message.header);
        if let Some(length) = fixed_len {
            if payload.len() != length {
                return Err(EINVAL);
            }
        } else {
            let text = payload.strip_suffix(&[0]).ok_or(EINVAL)?;
            if !returns_text(id) || payload.len() > call.message.header.wparam as usize
                || payload.len() > USER_WINDOW_TEXT_BYTES || text.contains(&0)
            {
                return Err(EINVAL);
            }
        }
        self.payloads[index][..payload.len()].copy_from_slice(payload);
        call.payload_length = payload.len();
        if fixed_len.is_some() {
            call.state = State::Answered(0, 0);
        }
        Ok(())
    }

    pub(crate) fn reply_context(&self, process: u32, token: u32) -> Result<(u32, SessionMessage), u32> {
        let index = self.receiving_slot(process, token)?;
        let sender = self.senders[index].as_ref().unwrap();
        Ok((sender.process, sender.invocation.as_ref().unwrap().message.header))
    }

    fn receiving_slot(&self, process: u32, token: u32) -> Result<usize, u32> {
        let (index, call) = self.senders.iter().enumerate().find_map(|(index, sender)| {
            let call = sender.as_ref()?.invocation.as_ref()?;
            (call.pm.is_none() && call.token == token).then_some((index, call))
        }).ok_or(ENOENT)?;
        if call.message.header.process != process {
            return Err(EPERM);
        }
        match call.state {
            State::Pending | State::ArmedClipboard(_) | State::PmLock(_) => Err(EPERM),
            State::Answered(..) | State::DispatchLocal => Err(EBUSY),
            State::Canceled => Err(ENOENT),
            State::Delivered => Ok(index),
        }
    }

    pub(crate) fn reply_payload(&self, slot: u8) -> &[u8] {
        let index = usize::from(slot);
        let Some(call) = self.senders[index].and_then(|sender| sender.invocation) else { return &[] };
        if !matches!(call.state, State::Answered(0, _)) {
            return &[];
        }
        if call.payload_length != 0 {
            &self.payloads[index][..call.payload_length]
        } else if call.pm.is_none() && returns_text(call.message.header.id) && call.message.header.wparam != 0 {
            b"\0"
        } else {
            &[]
        }
    }

    pub(crate) fn write_clipboard_paint(
        &mut self, process: u32, token: u32, offset: usize, length: usize, bytes: &[u8],
    ) -> Result<(), u32> {
        let index = self.receiving_slot(process, token)?;
        let call = self.senders[index].unwrap().invocation.unwrap();
        if call.message.header.id != WM_PAINTCLIPBOARD || length == 0 || bytes.is_empty()
            || length > call.paint_capacity || length > USER_CLIPBOARD_PAINT_MAX
        {
            return Err(EINVAL);
        }
        let end = offset.checked_add(bytes.len()).filter(|&end| end <= length).ok_or(EINVAL)?;
        let mut upload = match call.paint {
            Some(upload) if upload.length == length && upload.received == offset => upload,
            None if offset == 0 => PaintUpload { start: self.paint_offset(length)?, length, received: 0 },
            _ => return Err(EINVAL),
        };
        let storage = self.paint_storage.as_deref_mut().ok_or(ENOSPC)?;
        storage[upload.start + offset..upload.start + end].copy_from_slice(bytes);
        upload.received = end;
        self.senders[index].as_mut().unwrap().invocation.as_mut().unwrap().paint = Some(upload);
        Ok(())
    }

    fn paint_offset(&self, length: usize) -> Result<usize, u32> {
        let capacity = self.paint_storage.as_ref().map_or(0, |storage| storage.len());
        let mut start = 0usize;
        while let Some(end) = start.checked_add(length).filter(|&end| end <= capacity) {
            let overlap = self.senders.iter().flatten().filter_map(|sender| sender.invocation?.paint)
                .find(|upload| start < upload.start + upload.length && upload.start < end);
            match overlap {
                Some(upload) => start = upload.start + upload.length,
                None => return Ok(start),
            }
        }
        Err(ENOSPC)
    }

    pub(crate) fn clipboard_paint_result(&self, slot: u8) -> Option<&[u8]> {
        let call = self.senders[usize::from(slot)]?.invocation?;
        if call.pm.is_some() || call.message.header.id != WM_PAINTCLIPBOARD || !matches!(call.state, State::Answered(0, _)) {
            return None;
        }
        match call.paint {
            Some(upload) => self.paint_storage.as_deref()?.get(upload.start..upload.start + upload.length),
            None => Some(&[]),
        }
    }

    pub(crate) fn result_size(&self, slot: u8) -> usize {
        let Some(call) = self.senders[usize::from(slot)].and_then(|sender| sender.invocation) else { return 0 };
        match call.state {
            State::ArmedClipboard(_) | State::Canceled => USER_RESULT_BYTES,
            State::Answered(..) if self.clipboard_paint_result(slot).is_some() => USER_CLIPBOARD_PAINT_RESULT_BYTES,
            State::Answered(..) => USER_RESULT_BYTES + self.reply_payload(slot).len(),
            State::DispatchLocal => call.message.len(),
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
            if call.message.header.window == window && matches!(call.state, State::Pending) {
                call.state = State::Answered(ENOENT, 0);
            }
        }
    }

    pub(crate) fn pm_window_call_pending(&self, window: u32) -> bool {
        self.senders.iter().flatten().filter_map(|sender| sender.invocation).any(|call| {
            call.pm.is_some() && call.message.header.window == window
                && matches!(call.state, State::Pending | State::Delivered)
        })
    }

    pub(crate) fn reset_process(&mut self, process: u32) {
        for sender in self.senders.iter_mut().flatten() {
            if sender.process == process {
                sender.invocation = None;
            } else if let Some(call) = sender.invocation.as_mut() {
                if call.message.header.process == process && matches!(call.state, State::Pending | State::Delivered) {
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
    fn clipboard_paint_publishes_only_complete_streams_and_reuses_closed_storage() {
        let mut storage = [0; 10];
        let mut calls = SessionCalls::new().with_paint_storage(&mut storage);
        let first = calls.open(10, 4).unwrap();
        let second = calls.open(11, 5).unwrap();
        let header = SessionMessage { process: 20, window: 7, id: WM_PAINTCLIPBOARD, wparam: 4, lparam: 0 };
        let rectangle = [0; USER_CLIPBOARD_RECT_BYTES];
        calls.initiate_paint(first, header, rectangle, 6).unwrap();
        calls.initiate_paint(second, header, rectangle, 6).unwrap();
        let (outer, _, _) = calls.receive(20, USER_CALL_BYTES + rectangle.len()).unwrap();
        let (inner, _, _) = calls.receive(20, USER_CALL_BYTES + rectangle.len()).unwrap();
        assert_eq!(calls.write_clipboard_paint(21, outer, 0, 6, b"abc"), Err(EPERM));
        assert_eq!(calls.write_clipboard_paint(20, outer, 0, 7, b"abc"), Err(EINVAL));
        calls.write_clipboard_paint(20, outer, 0, 6, b"abc").unwrap();
        assert_eq!(calls.write_clipboard_paint(20, outer, 2, 6, b"def"), Err(EINVAL));
        assert_eq!(calls.write_clipboard_paint(20, inner, 0, 5, b"12345"), Err(ENOSPC));
        calls.write_clipboard_paint(20, inner, 0, 4, b"1234").unwrap();
        assert!(calls.clipboard_paint_result(first).is_none());
        calls.reply(20, inner, 0, 0).unwrap();
        assert_eq!(calls.clipboard_paint_result(second), Some(b"1234".as_slice()));
        calls.reply(20, outer, 0, 0).unwrap();
        assert_eq!(calls.result(first), Ok(CallResult::Returned(EIO, 0)));
        assert!(calls.clipboard_paint_result(first).is_none());
        calls.close(first);
        let retry = calls.open(10, 4).unwrap();
        calls.initiate_paint(retry, header, rectangle, 6).unwrap();
        let (token, _, _) = calls.receive(20, USER_CALL_BYTES + rectangle.len()).unwrap();
        calls.write_clipboard_paint(20, token, 0, 6, b"abc").unwrap();
        calls.write_clipboard_paint(20, token, 3, 6, b"def").unwrap();
        calls.reply(20, token, 0, 0).unwrap();
        assert_eq!(calls.result_size(retry), USER_CLIPBOARD_PAINT_RESULT_BYTES);
        assert_eq!(calls.clipboard_paint_result(retry), Some(b"abcdef".as_slice()));
        assert_eq!(calls.clipboard_paint_result(second), Some(b"1234".as_slice()));
    }

    #[test]
    fn clipboard_name_is_bounded_and_only_the_delivered_owner_can_write_it() {
        let mut calls = SessionCalls::new();
        let slot = calls.open(10, 4).unwrap();
        let header = SessionMessage { process: 20, window: 7, id: WM_ASKCBFORMATNAME, wparam: 4, lparam: 0 };
        calls.initiate(slot, header).unwrap();
        assert_eq!(calls.write_payload(20, 1, b"abc\0"), Err(EPERM));
        let (token, _, _) = calls.receive(20, USER_CALL_BYTES).unwrap();
        assert_eq!(calls.write_payload(30, token, b"abc\0"), Err(EPERM));
        assert_eq!(calls.write_payload(20, token, b"\0x\0"), Err(EINVAL));
        assert_eq!(calls.write_payload(20, token, b"abc"), Err(EINVAL));
        assert_eq!(calls.write_payload(20, token, b"abcd\0"), Err(EINVAL));
        calls.write_payload(20, token, b"abc\0").unwrap();
        assert_eq!(calls.result(slot), Err(EAGAIN));
        assert!(calls.reply_payload(slot).is_empty());
        calls.reply(20, token, 0, 0).unwrap();
        assert_eq!(calls.result_size(slot), USER_RESULT_BYTES + 4);
        assert_eq!(calls.reply_payload(slot), b"abc\0");
        assert_eq!(calls.write_payload(20, token, b"z\0"), Err(EBUSY));
        calls.close(slot);
        let slot = calls.open(10, 4).unwrap();
        calls.initiate(slot, header).unwrap();
        let (token, _, _) = calls.receive(20, USER_CALL_BYTES).unwrap();
        calls.reply(20, token, 0, 0).unwrap();
        assert_eq!(calls.reply_payload(slot), b"\0");
    }

    #[test]
    fn parent_identity_reply_carries_two_words() {
        let mut calls = SessionCalls::new();
        let slot = calls.open(10, 4).unwrap();
        let message = SessionMessage {
            process: 20, window: 7, id: USER_QUERY_WINDOW_PARENT,
            wparam: USER_PARENT_IDENTITY, lparam: 0,
        };
        calls.initiate(slot, message).unwrap();
        let (token, _, _) = calls.receive(20, USER_CALL_BYTES).unwrap();
        let mut identity = [0; 8];
        identity[..4].copy_from_slice(&30u32.to_le_bytes());
        identity[4..].copy_from_slice(&0xfedc_ba98_u32.to_le_bytes());
        assert_eq!(calls.write_payload(20, token, &identity[..4]), Err(EINVAL));
        assert_eq!(calls.write_payload(20, token, &identity), Ok(()));
        assert_eq!(calls.result(slot), Ok(CallResult::Returned(0, 0)));
        assert_eq!(calls.reply_payload(slot), identity);
    }

    #[test]
    fn a_short_receive_keeps_the_rectangle_call_pending() {
        let mut calls = SessionCalls::new();
        let slot = calls.open(10, 4).unwrap();
        let header = SessionMessage { process: 20, window: 7, id: 0x030b, wparam: 4, lparam: 0 };
        let rectangle = [0x80; USER_CLIPBOARD_RECT_BYTES];
        calls.notify_rectangle(slot, header, rectangle).unwrap();
        assert_eq!(calls.pending_bytes(20), USER_CALL_BYTES + rectangle.len());
        assert_eq!(calls.receive(20, USER_CALL_BYTES), Err(EINVAL));
        assert_eq!(calls.reply(20, 1, 0, 0), Err(EPERM));
        let (token, message, _) = calls.receive(20, USER_CALL_BYTES + rectangle.len()).unwrap();
        let mut output = [0; USER_MESSAGE_BYTES + USER_CLIPBOARD_RECT_BYTES];
        assert_eq!(message.write(&mut output), output.len());
        assert_eq!(&output[..USER_MESSAGE_BYTES], &header.to_bytes());
        assert_eq!(&output[USER_MESSAGE_BYTES..], &rectangle);
        assert_eq!(calls.reply(20, token, 0, 7), Ok(()));
        assert_eq!(calls.result(slot), Ok(CallResult::Returned(0, 7)));
    }

    #[test]
    fn only_the_receiving_process_can_answer_a_delivered_call() {
        let mut calls = SessionCalls::new();
        let slot = calls.open(10, 4).unwrap();
        let message = SessionMessage { process: 20, window: 7, id: 0x400, wparam: 0, lparam: 0 };
        calls.initiate(slot, message).unwrap();
        assert_eq!(calls.result(slot), Err(EAGAIN));
        assert_eq!(calls.reply(20, 1, 0, 5), Err(EPERM));
        let (token, request, _) = calls.receive(20, USER_CALL_BYTES).unwrap();
        assert_eq!(request, message.into());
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
        assert_eq!(calls.receive(20, USER_CALL_BYTES), Err(EAGAIN));
        assert_eq!(calls.result(slot), Ok(CallResult::Returned(ENOENT, 0)));

        calls.close(slot);
        let slot = calls.open(10, 4).unwrap();
        calls.initiate(slot, message).unwrap();
        let (token, _, _) = calls.receive(20, USER_CALL_BYTES).unwrap();
        calls.close(slot);
        assert_eq!(calls.reply(20, token, 0, 1), Err(ENOENT));
    }
}
