use crate::{
    Error, Point, User, WindowHandle, WindowProc, APPLICATION_TIMER_SLOTS, TIMER_SLOTS,
    MAX_DEVICE_MESSAGE_QUEUE, MAX_MESSAGE_QUEUE,
};

pub const WM_CREATE: u32 = 0x0001;
pub const WM_DESTROY: u32 = 0x0002;
pub const WM_NCCREATE: u32 = 0x0081;
pub const WM_NCDESTROY: u32 = 0x0082;
pub const WM_MOVE: u32 = 0x0003;
pub const WM_SIZE: u32 = 0x0005;
pub const SIZENORMAL: u32 = 0;
pub const SIZEICONIC: u32 = 1;
pub const SIZEFULLSCREEN: u32 = 2;
pub const SIZEZOOMSHOW: u32 = 3;
pub const SIZEZOOMHIDE: u32 = 4;
pub const WM_ACTIVATE: u32 = 0x0006;
pub const WM_SETFOCUS: u32 = 0x0007;
pub const WM_KILLFOCUS: u32 = 0x0008;
pub const WM_SETVISIBLE: u32 = 0x0009;
pub const WM_ENABLE: u32 = 0x000a;
pub const WM_SETREDRAW: u32 = 0x000b;
pub const WM_GETTEXTLENGTH: u32 = 0x000e;
pub const WM_PAINT: u32 = 0x000f;
pub const WM_CLOSE: u32 = 0x0010;
pub const WM_QUERYENDSESSION: u32 = 0x0011;
pub const WM_QUIT: u32 = 0x0012;
pub const WM_QUERYOPEN: u32 = 0x0013;
pub const WM_ERASEBKGND: u32 = 0x0014;
pub const WM_SYSCOLORCHANGE: u32 = 0x0015;
pub const WM_ENDSESSION: u32 = 0x0016;
pub const WM_SYSTEMERROR: u32 = 0x0017;
pub const WM_SHOWWINDOW: u32 = 0x0018;
pub const SW_PARENTCLOSING: i32 = 1;
pub const SW_OTHERZOOM: i32 = 2;
pub const SW_PARENTOPENING: i32 = 3;
pub const SW_OTHERUNZOOM: i32 = 4;
pub const WM_ACTIVATEAPP: u32 = 0x001c;
pub const WM_CTLCOLOR: u32 = 0x0019;
pub const WM_NCCALCSIZE: u32 = 0x0083;
pub const WM_NCHITTEST: u32 = 0x0084;
pub const WM_NCPAINT: u32 = 0x0085;
pub const WM_NCACTIVATE: u32 = 0x0086;
pub const WM_GETDLGCODE: u32 = 0x0087;
pub const HTERROR: i32 = -2;
pub const HTTRANSPARENT: i32 = -1;
pub const HTNOWHERE: i32 = 0;
pub const HTCLIENT: i32 = 1;
pub const HTCAPTION: i32 = 2;
pub const HTSYSMENU: i32 = 3;
pub const HTGROWBOX: i32 = 4;
pub const HTMENU: i32 = 5;
pub const HTHSCROLL: i32 = 6;
pub const HTVSCROLL: i32 = 7;
pub const WM_NCMOUSEMOVE: u32 = 0x00a0;
pub const WM_NCLBUTTONDOWN: u32 = 0x00a1;
pub const WM_NCLBUTTONUP: u32 = 0x00a2;
pub const WM_NCLBUTTONDBLCLK: u32 = 0x00a3;
pub const WM_NCRBUTTONDOWN: u32 = 0x00a4;
pub const WM_NCRBUTTONUP: u32 = 0x00a5;
pub const WM_NCRBUTTONDBLCLK: u32 = 0x00a6;
pub const WM_NCMBUTTONDOWN: u32 = 0x00a7;
pub const WM_NCMBUTTONUP: u32 = 0x00a8;
pub const WM_NCMBUTTONDBLCLK: u32 = 0x00a9;
pub const WM_KEYDOWN: u32 = 0x0100;
pub const WM_KEYUP: u32 = 0x0101;
pub const WM_CHAR: u32 = 0x0102;
pub const WM_DEADCHAR: u32 = 0x0103;
pub const WM_SYSKEYDOWN: u32 = 0x0104;
pub const WM_SYSKEYUP: u32 = 0x0105;
pub const WM_SYSCHAR: u32 = 0x0106;
pub const WM_SYSDEADCHAR: u32 = 0x0107;

pub(crate) const ALT_CONTEXT: i32 = 1 << 29;

/// OEM USER ordinal 362 maps system keyboard messages without Alt context to ordinary ones.
pub const fn normalize_system_key_message(id: u32, lparam: i32) -> u32 {
    if id >= WM_SYSKEYDOWN && id <= WM_SYSDEADCHAR && lparam & ALT_CONTEXT == 0 {
        id - WM_SYSKEYDOWN + WM_KEYDOWN
    } else {
        id
    }
}

pub const WM_INITDIALOG: u32 = 0x0110;
pub const WM_COMMAND: u32 = 0x0111;
pub const WM_SYSCOMMAND: u32 = 0x0112;
pub const WM_TIMER: u32 = 0x0113;
pub const WM_HSCROLL: u32 = 0x0114;
pub const WM_VSCROLL: u32 = 0x0115;
pub const WM_INITMENU: u32 = 0x0116;
pub const WM_INITMENUPOPUP: u32 = 0x0117;
pub const WM_SYSTIMER: u32 = 0x0118;
pub const WM_MOUSEMOVE: u32 = 0x0200;
pub const WM_LBUTTONDOWN: u32 = 0x0201;
pub const WM_LBUTTONUP: u32 = 0x0202;
pub const WM_LBUTTONDBLCLK: u32 = 0x0203;
pub const WM_RBUTTONDOWN: u32 = 0x0204;
pub const WM_RBUTTONUP: u32 = 0x0205;
pub const WM_RBUTTONDBLCLK: u32 = 0x0206;
pub const WM_MBUTTONDOWN: u32 = 0x0207;
pub const WM_MBUTTONUP: u32 = 0x0208;
pub const WM_MBUTTONDBLCLK: u32 = 0x0209;
pub const MK_LBUTTON: u32 = 0x0001;
pub const MK_RBUTTON: u32 = 0x0002;
pub const MK_MBUTTON: u32 = 0x0010;
pub const VK_LBUTTON: u32 = 0x01;
pub const VK_RBUTTON: u32 = 0x02;
pub const VK_MBUTTON: u32 = 0x04;
pub const VK_SHIFT: u32 = 0x10;
pub const WM_CUT: u32 = 0x0300;
pub const WM_COPY: u32 = 0x0301;
pub const WM_PASTE: u32 = 0x0302;
pub const WM_CLEAR: u32 = 0x0303;
pub const WM_RENDERFORMAT: u32 = 0x0305;
pub const WM_RENDERALLFORMATS: u32 = 0x0306;
pub const WM_DESTROYCLIPBOARD: u32 = 0x0307;
pub const WM_DRAWCLIPBOARD: u32 = 0x0308;
pub const WM_PAINTCLIPBOARD: u32 = 0x0309;
pub const WM_VSCROLLCLIPBOARD: u32 = 0x030a;
pub const WM_SIZECLIPBOARD: u32 = 0x030b;
pub const WM_ASKCBFORMATNAME: u32 = 0x030c;
pub const WM_CHANGECBCHAIN: u32 = 0x030d;
pub const WM_HSCROLLCLIPBOARD: u32 = 0x030e;
pub const WM_USER: u32 = 0x0400;
pub const WH_MSGFILTER: i32 = -1;
pub const WH_JOURNALRECORD: i32 = 0;
pub const WH_KEYBOARD: i32 = 2;
pub const WH_GETMESSAGE: i32 = 3;
pub const WH_CALLWNDPROC: i32 = 4;
pub const MSGF_DIALOGBOX: i32 = 0;
pub const MSGF_MESSAGEBOX: i32 = 1;
pub const MSGF_MENU: i32 = 2;
pub(crate) const DEFAULT_DOUBLE_CLICK_TIME: u32 = 500;
const KEY_DOWN: u8 = 0x80;
const KEY_TOGGLED: u8 = 0x01;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Message {
    pub window: Option<WindowHandle>,
    pub id: u32,
    pub wparam: u32,
    pub lparam: i32,
    /// Milliseconds on the application clock when this message was queued.
    pub time: u32,
    /// Full monotonic timestamp used by the OEM clock conversion.
    pub time_us: u64,
    pub screen_point: Point,
    /// 32-bit client coordinates for mouse, move and size notifications.
    pub client_point: Point,
    /// Bounds in viewer client coordinates for WM_SIZECLIPBOARD or WM_PAINTCLIPBOARD.
    pub clipboard_rect: Option<crate::Rect>,
    /// Sender of a control notification. WM_COMMAND carries the control ID
    /// and notification code. WM_HSCROLL and WM_VSCROLL carry the request
    /// and signed thumb position.
    pub source_window: Option<WindowHandle>,
    /// Session identity of a control whose notification crossed the process boundary.
    pub session_source_window: Option<crate::SessionWindow>,
    pub modifiers: crate::KeyModifiers,
    /// Callback captured when USER returns a timer message.
    pub timer_proc: Option<TimerProc>,
    /// Originating task for a timer retrieved from a graphical session.
    pub timer_process: Option<u32>,
}

impl Message {
    pub(crate) fn set_timestamp(&mut self, time_us: u64) {
        self.time = (time_us / 1_000) as u32;
        self.time_us = time_us;
    }

    pub const fn window(window: WindowHandle, id: u32, wparam: u32, lparam: i32) -> Self {
        let mut message = Self::application(id, wparam, lparam);
        message.window = Some(window);
        message
    }

    pub const fn application(id: u32, wparam: u32, lparam: i32) -> Self {
        Self {
            window: None,
            id,
            wparam,
            lparam,
            time: 0,
            time_us: 0,
            screen_point: Point::new(0, 0),
            client_point: Point::new(0, 0),
            clipboard_rect: None,
            source_window: None,
            session_source_window: None,
            modifiers: crate::KeyModifiers {
                shift: false,
                control: false,
            },
            timer_proc: None,
            timer_process: None,
        }
    }
}

/// Characters produced by the input driver's active keyboard layout.
pub enum KeyTranslation<'a> {
    Character(char),
    Characters(&'a [char]),
    DeadCharacters(&'a [char]),
}

/// Platform translation used when USER owns the dialog message loop.
pub type KeyboardLayout = fn(&Message) -> KeyTranslation<'static>;

#[derive(Clone, Copy)]
pub(crate) struct PendingQuit {
    pub(crate) message: Message,
    pub(crate) observed: bool,
}

#[derive(Clone, Copy)]
pub(crate) struct QueuedMessage {
    message: Message,
    source: QueueSource,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum QueueSource {
    Posted,
    PostedPointer,
    Input,
    KeyRepeat,
    PointerMotion,
}

impl QueueSource {
    fn is_posted(self) -> bool {
        matches!(self, Self::Posted | Self::PostedPointer)
    }

    fn for_post(message: Message) -> Self {
        if message.window.is_some() && matches!(message.id,
            WM_MOUSEMOVE..=WM_MBUTTONDBLCLK | WM_NCMOUSEMOVE..=WM_NCMBUTTONDBLCLK | WM_NCHITTEST)
        {
            Self::PostedPointer
        } else {
            Self::Posted
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum QueueRead {
    Probe,
    Peek,
    Remove,
}

pub type MessageFilterProc = fn(&mut User, &mut Message, i32) -> bool;

pub type SessionReplyPort = fn(u32, Result<i32, Error>) -> Result<bool, Error>;

pub(crate) struct SentReply {
    token: u32,
    send: SessionReplyPort,
    replied: bool,
    clipboard_name_capacity: Option<u32>,
    clipboard_paint: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct MessageFilter {
    /// When specified, accept messages addressed to this window or a child.
    pub window: Option<WindowHandle>,
    /// Inclusive forward bounds. Reversed bounds accept IDs strictly outside
    /// the specified interval. Quit always passes the filter.
    pub range: Option<(u32, u32)>,
}

pub(crate) enum ScrollKeyRepeat {
    Empty,
    Blocked,
    Taken(Message),
}

impl MessageFilter {
    // Zero is never allocated as a native window handle.
    const APPLICATION_TARGET: WindowHandle = WindowHandle(0);

    /// Use the GetMessage/PeekMessage convention that a zero maximum is open-ended.
    pub const fn from_oem_bounds(window: Option<WindowHandle>, min: u32, max: u32) -> Self {
        Self { window, range: Some((min, if max == 0 { u32::MAX } else { max })) }
    }

    pub(crate) fn includes_id(&self, id: u32) -> bool {
        self.range.is_none_or(|(low, high)| {
            if low <= high { (low..=high).contains(&id) } else { id < high || id > low }
        })
    }

    /// Select messages addressed to the application, using the OEM HWND 1 rule.
    pub const fn application_messages(range: Option<(u32, u32)>) -> Self {
        Self { window: Some(Self::APPLICATION_TARGET), range }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct TimerProc(pub WindowProc);

impl PartialEq for TimerProc {
    fn eq(&self, other: &Self) -> bool {
        core::ptr::fn_addr_eq(self.0, other.0)
    }
}

impl Eq for TimerProc {}

#[derive(Clone, Copy)]
pub(crate) struct Timer {
    window: Option<WindowHandle>,
    kind: TimerKind,
    id: u32,
    message_id: u32,
    cadence: TimerCadence,
    expired: bool,
    procedure: Option<TimerProc>,
    session_owner: Option<crate::SessionWindow>,
}

/// A zero-based slot in the shared USER timer table.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(transparent)]
pub struct TimerSlot(u32);

impl TimerSlot {
    const OEM_BASE: u32 = 0x4eef;
    const OEM_STRIDE: u32 = 16;

    pub const fn index(self) -> u32 {
        self.0
    }

    /// Offset of the corresponding entry in the CompuData OEM code segment.
    pub const fn oem_offset(self) -> u32 {
        Self::OEM_BASE + self.0 * Self::OEM_STRIDE
    }

    fn from_oem_offset(offset: u32) -> Option<Self> {
        let relative = offset.checked_sub(Self::OEM_BASE)?;
        let index = relative / Self::OEM_STRIDE;
        (relative.is_multiple_of(Self::OEM_STRIDE) && index < TIMER_SLOTS as u32)
            .then_some(Self(index))
    }
}

struct ArmedTimer {
    id: u32,
    slot: TimerSlot,
}

#[derive(Clone, Copy)]
pub struct TimerRegistration {
    pub owner: crate::SessionWindow,
    pub slot: u8,
    pub id: u32,
    pub system: bool,
}

#[derive(Clone, Copy)]
pub struct TimerSession {
    pub process: fn() -> Result<u32, Error>,
    pub occupied: fn() -> Result<u32, Error>,
    /// False indicates that an allocation lost its slot to a concurrent request.
    pub update: fn(TimerRegistration, bool) -> Result<bool, Error>,
    /// Call commit when the server accepts cancellation, before reading its reply.
    pub cancel: fn(TimerRegistration, &mut dyn FnMut()) -> Result<Option<u32>, Error>,
}

pub(crate) const OEM_TIMER_RESOLUTION_US: u32 = 54_925;
const CARET_TIMER_ID: u32 = u32::MAX;

#[derive(Clone, Copy)]
pub(crate) struct TimerCadence {
    period_us: u64,
    deadline_us: u64,
}

impl TimerCadence {
    fn new(now_us: u64, interval_ms: u32, resolution_us: u32) -> Self {
        let resolution_us = u64::from(resolution_us);
        let requested_us = u64::from(interval_ms) * 1_000;
        // OEM rounds up when the remainder reaches half the quantum, rounded down.
        let ticks = ((requested_us + resolution_us.div_ceil(2)) / resolution_us).max(1);
        let period_us = ticks * resolution_us;
        Self {
            period_us,
            deadline_us: (now_us - now_us % resolution_us).wrapping_add(period_us),
        }
    }

    pub(crate) fn remaining_ms(self, now_us: u64) -> u32 {
        let remaining = self.deadline_us.wrapping_sub(now_us).div_ceil(1_000);
        u32::try_from(remaining).unwrap_or(u32::MAX)
    }

    pub(crate) fn defer(&mut self, elapsed_us: u64) {
        self.deadline_us = self.deadline_us.wrapping_add(elapsed_us);
    }

    pub(crate) fn take_elapsed(&mut self, now_us: u64) -> u64 {
        let late = now_us.wrapping_sub(self.deadline_us);
        if late > i64::MAX as u64 {
            return 0;
        }
        self.deadline_us = now_us.wrapping_add(self.period_us - late % self.period_us);
        1 + late / self.period_us
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimerKind {
    Application,
    System,
}

#[derive(Clone, Copy)]
pub(crate) struct MouseClick {
    window: WindowHandle,
    hit: i32,
    down: u32,
    point: Point,
    remaining_ms: u32,
    released: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HardwareKeyContext {
    pub control_down: bool,
    pub alt_down: bool,
    pub previous_key_down: Option<bool>,
}

/// Read the clock port on demand and return wrapping milliseconds since boot.
/// The caller supplies the same boot clock that it uses to advance USER.
pub fn get_current_time<E>(boot_millis: impl FnOnce() -> Result<u64, E>) -> Result<u32, E> {
    boot_millis().map(|millis| millis as u32)
}

impl User {
    /// Bind timers to the graphical session's shared slot table.
    pub const fn with_timer_session(mut self, session: TimerSession) -> Self {
        assert!(self.window_session.is_some() && self.timer_session.is_none());
        self.timer_session = Some(session);
        self
    }

    /// Read the five desktop hook slots exported by OEM USER ordinal 413.
    pub fn window_hook_slots(&self) -> &[Option<MessageFilterProc>; 5] {
        &self.hook_slots
    }

    /// Replace a supported hook and return the previous procedure.
    pub fn set_windows_hook(
        &mut self, kind: i32, filter: Option<MessageFilterProc>,
    ) -> Result<Option<MessageFilterProc>, Error> {
        let slot = match kind {
            WH_MSGFILTER => &mut self.message_filter_proc,
            WH_JOURNALRECORD | WH_KEYBOARD | WH_GETMESSAGE | WH_CALLWNDPROC => &mut self.hook_slots[kind as usize],
            _ => return Err(Error::Unsupported),
        };
        Ok(core::mem::replace(slot, filter))
    }

    fn record_input_sample(&mut self, mut sample: Message) {
        if let Some(record) = self.hook_slots[WH_JOURNALRECORD as usize] {
            record(self, &mut sample, 0);
        }
    }

    /// Give the installed filter a chance to edit or consume a message.
    pub fn call_msg_filter(&mut self, message: &mut Message, code: i32) -> bool {
        self.message_filter_proc.is_some_and(|filter| filter(self, message, code))
    }

    pub(crate) fn notify_control(&mut self, handle: WindowHandle, notification: i32) {
        if let Ok(window) = self.window(handle) {
            let Some(id) = window.control_id else {
                return;
            };
            let mut message = Message::window(window.parent, WM_COMMAND, id, notification);
            message.source_window = Some(handle);
            let _ = self.send_local_message(message, None);
        }
    }

    /// OEM ordinal 412, the EnumWindows callback used by broadcast SendMessage.
    pub fn send_broadcast_to_window(
        &mut self,
        window: WindowHandle,
        id: u32,
        wparam: u32,
        lparam: i32,
    ) -> bool {
        let _ = self.send_message(window, id, wparam, lparam);
        true
    }

    /// Send synchronously. A broadcast visits top-level windows and returns 1
    /// on completion. The session carries broadcasts from WM_USER upward.
    pub fn send_message(
        &mut self,
        handle: WindowHandle,
        id: u32,
        wparam: u32,
        lparam: i32,
    ) -> Result<i32, Error> {
        if handle == WindowHandle::BROADCAST {
            if let Some(session) = self.window_session.filter(|_| id >= WM_USER) {
                return (session.send_broadcast)(self, id, wparam, lparam);
            }
            self.enum_windows(0, |user, window, _| {
                user.send_broadcast_to_window(window, id, wparam, lparam)
            });
            return Ok(1);
        }
        self.send_local_message(Message::window(handle, id, wparam, lparam), None)
    }

    /// Send to a local window with its desktop surface available to the procedure.
    pub fn send_message_to_window_on_display(
        &mut self, handle: WindowHandle, id: u32, wparam: u32, lparam: i32,
        gdi: &mut dcpu32_gdi::Gdi<'_>, dc: dcpu32_gdi::DcHandle,
    ) -> Result<i32, Error> {
        self.send_local_message(Message::window(handle, id, wparam, lparam), Some((gdi, dc)))
    }

    pub(crate) fn send_local_message(
        &mut self,
        mut message: Message,
        display: Option<(&mut dcpu32_gdi::Gdi<'_>, dcpu32_gdi::DcHandle)>,
    ) -> Result<i32, Error> {
        if self.hook_slots[WH_CALLWNDPROC as usize].is_some() {
            let handle = message.window.ok_or(Error::InvalidWindow)?;
            self.window(handle)?;
            let was_size = message.id == WM_SIZE;
            let source = message.source_window;
            let session_source = message.session_source_window;
            self.call_send_hook(&mut message, None);
            let dimensions = message.client_point;
            message = Message::window(handle, message.id, message.wparam, message.lparam);
            message.source_window = source;
            message.session_source_window = session_source;
            if was_size && message.id == WM_SIZE {
                message.client_point = dimensions;
            }
        }
        self.dispatch_local_message(self.stamp(message), display)
    }

    /// Session destination while a sender-side WH_CALLWNDPROC hook is running.
    pub fn session_hook_target(&self) -> Option<crate::SessionWindow> {
        self.session_hook_target
    }

    /// Apply the sender's hook before encoding a scalar session send.
    pub fn prepare_session_send(&mut self, target: crate::SessionWindow, mut message: Message) -> Message {
        self.call_send_hook(&mut message, Some(target));
        message
    }

    pub(crate) fn filter_dispatch_message(&mut self, message: Message) -> Message {
        if message.window.is_none() || self.hook_slots[WH_CALLWNDPROC as usize].is_none()
            || matches!(message.id, WM_TIMER | WM_SYSTIMER) && message.timer_proc.is_some()
        {
            return message;
        }
        let mut arguments = message;
        let enclosing_call = self.sent_reply.take();
        self.call_send_hook(&mut arguments, None);
        self.sent_reply = enclosing_call;
        Message { id: arguments.id, wparam: arguments.wparam, lparam: arguments.lparam, ..message }
    }

    fn call_send_hook(&mut self, message: &mut Message, target: Option<crate::SessionWindow>) {
        if let Some(hook) = self.hook_slots[WH_CALLWNDPROC as usize] {
            let previous = core::mem::replace(&mut self.session_hook_target, target);
            hook(self, message, 0);
            self.session_hook_target = previous;
        }
    }

    pub fn post_message(&mut self, message: Message) -> Result<(), Error> {
        self.enqueue_message(self.stamp_queue_message(message), QueueSource::for_post(message))
    }

    /// Initialize the task's USER queue and acquire its session identity, if configured.
    pub fn init_app(&mut self) -> Result<(), Error> {
        const INITIAL_QUEUE_RECORDS: u32 = 8;
        if !self.app_initialized && self.posted_queue_len > INITIAL_QUEUE_RECORDS as usize {
            return Err(Error::Capacity);
        }
        if self.window_session.is_some() {
            self.session_window(WindowHandle::DESKTOP)?;
        }
        if !self.app_initialized {
            self.set_message_queue_capacity(INITIAL_QUEUE_RECORDS)?;
            self.app_initialized = true;
        }
        Ok(())
    }

    pub const fn with_posted_queue_session(mut self, session: crate::PostedQueueSession) -> Self {
        self.posted_queue_session = Some(session);
        self
    }

    /// Enrol the current process or reconcile occupancy after a failed report.
    pub fn sync_session_posted_queue(&mut self) -> Result<(), Error> {
        self.publish_posted_queue(self.queue_capacity, self.posted_queue_len, false).map(|_| ())
    }

    fn publish_posted_queue(&mut self, capacity: usize, local: usize, reserve: bool) -> Result<bool, Error> {
        let (Some(queue), Some(session)) = (self.posted_queue_session, self.window_session) else {
            return Ok(true);
        };
        let process = (session.process)()?;
        if self.posted_queue_owner != Some(process) {
            self.session_window(WindowHandle::DESKTOP)?;
        }
        let accepted = (queue.publish)(capacity as u32, local as u32, reserve)?;
        self.posted_queue_owner = Some(process);
        Ok(accepted)
    }

    fn reserve_local_post(&mut self) -> Result<(), Error> {
        let Some(queue) = self.posted_queue_session else { return Ok(()) };
        while self.can_receive_posted_message() {
            if self.publish_posted_queue(self.queue_capacity, self.posted_queue_len + 1, true)? {
                return Ok(());
            }
            (queue.receive)(self)?;
        }
        Err(Error::Capacity)
    }

    /// Configure this task's posted-message capacity while preserving queued records.
    pub fn set_message_queue_capacity(&mut self, records: u32) -> Result<(), Error> {
        if records == 0 || records > MAX_MESSAGE_QUEUE as u32 {
            return Err(Error::InvalidParameter);
        }
        if (records as usize) < self.posted_queue_len {
            return Err(Error::Capacity);
        }
        self.publish_posted_queue(records as usize, self.posted_queue_len, false)?;
        self.queue_capacity = records as usize;
        Ok(())
    }

    pub fn available_message_slots(&self) -> u32 {
        (self.queue_capacity - self.posted_queue_len) as u32
    }

    pub fn can_receive_posted_message(&self) -> bool {
        self.available_message_slots() != 0
    }

    pub fn receive_posted_message(
        &mut self,
        target: Option<crate::SessionWindow>,
        id: u32,
        wparam: u32,
        lparam: i32,
        time: u32,
    ) -> Result<(), Error> {
        self.receive_posted_message_at(target, id, wparam, lparam, self.expand_message_time(time))
    }

    pub fn receive_posted_message_at(
        &mut self, target: Option<crate::SessionWindow>, id: u32, wparam: u32, lparam: i32,
        time_us: u64,
    ) -> Result<(), Error> {
        self.receive_posted_message_with_pointer(target, id, wparam, lparam, time_us, self.routed_mouse_position())
    }

    pub fn receive_posted_message_with_pointer(
        &mut self, target: Option<crate::SessionWindow>, id: u32, wparam: u32, lparam: i32,
        time_us: u64, position: Point,
    ) -> Result<(), Error> {
        let message = Message::application(id, wparam, lparam);
        self.receive_session_post(target, message, time_us, position)
    }

    /// Import a control notification after the session has validated its source.
    pub fn receive_posted_control_message(
        &mut self, target: crate::SessionWindow, source: crate::SessionWindow,
        mut message: Message, time_us: u64, position: Point,
    ) -> Result<(), Error> {
        message.session_source_window = Some(source);
        message.source_window = if source.process == target.process {
            self.session_handle(source).ok()
        } else {
            None
        };
        self.receive_session_post(Some(target), message, time_us, position)
    }

    fn receive_session_post(
        &mut self, target: Option<crate::SessionWindow>, mut message: Message, time_us: u64, position: Point,
    ) -> Result<(), Error> {
        let before = self.posted_queue_len;
        let result = (|| {
            message.window = target.map(|target| self.session_handle(target)).transpose()?;
            message.set_timestamp(time_us);
            message.screen_point = position;
            self.enqueue_message_with_reservation(message, QueueSource::for_post(message), true)
        })();
        if self.posted_queue_len == before {
            self.sync_session_posted_queue()?;
        }
        result
    }

    pub fn session_handle(&self, target: crate::SessionWindow) -> Result<WindowHandle, Error> {
        self.windows.iter().flatten()
            .find(|window| !window.destroying && window.session_window == Some(target))
            .map(|window| window.handle).ok_or(Error::InvalidWindow)
    }

    pub fn dispatch_local_sent_message(
        &mut self, target: crate::SessionWindow, message: Message,
    ) -> Result<i32, Error> {
        let window = self.session_handle(target)?;
        self.dispatch_message(self.stamp(Message { window: Some(window), ..message }))
    }

    /// Call the destination procedure directly and return its result to the sender.
    pub fn dispatch_sent_message(
        &mut self, target: crate::SessionWindow, message: Message, token: u32, send: SessionReplyPort,
    ) -> Result<(), Error> {
        self.dispatch_sent_message_impl(target, message, token, send, None)
    }

    /// Deliver a synchronous session call using the recipient's desktop surface.
    pub fn dispatch_sent_message_on_display(
        &mut self, target: crate::SessionWindow, message: Message, token: u32, send: SessionReplyPort,
        gdi: &mut dcpu32_gdi::Gdi<'_>, dc: dcpu32_gdi::DcHandle,
    ) -> Result<(), Error> {
        self.dispatch_sent_message_impl(target, message, token, send, Some((gdi, dc)))
    }

    fn dispatch_sent_message_impl(
        &mut self, target: crate::SessionWindow, message: Message, token: u32, send: SessionReplyPort,
        display: Option<(&mut dcpu32_gdi::Gdi<'_>, dcpu32_gdi::DcHandle)>,
    ) -> Result<(), Error> {
        let window = match self.session_handle(target) {
            Ok(window) => window,
            Err(error) => return send(token, Err(error)).map(|_| ()),
        };
        let screen_point = message.screen_point;
        let mut message = self.stamp(Message { window: Some(window), ..message });
        if message.id == WM_SYSCOMMAND && message.session_source_window.is_some() {
            message.screen_point = screen_point;
        }
        let clipboard_name_capacity = (message.id == WM_ASKCBFORMATNAME).then_some(message.wparam);
        let previous = self.sent_reply.replace(SentReply {
            token, send, replied: false, clipboard_name_capacity,
            clipboard_paint: message.id == WM_PAINTCLIPBOARD,
        });
        let result = self.dispatch_message_inner(message, display);
        let current = core::mem::replace(&mut self.sent_reply, previous).unwrap();
        if !current.replied {
            send(token, result)?;
        }
        Ok(())
    }

    /// Release the caller of the innermost cross-process SendMessage.
    pub fn reply_message(&mut self, value: i32) -> Result<bool, Error> {
        let Some(reply) = self.sent_reply.as_mut().filter(|reply| !reply.replied) else {
            return Ok(false);
        };
        let sent = (reply.send)(reply.token, Ok(value))?;
        reply.replied = true;
        Ok(sent)
    }

    /// Return the reply token and capacity while handling WM_ASKCBFORMATNAME.
    pub fn clipboard_name_request(&self) -> Option<(u32, u32)> {
        let reply = self.sent_reply.as_ref().filter(|reply| !reply.replied)?;
        Some((reply.token, reply.clipboard_name_capacity?))
    }

    /// Return the token while handling WM_PAINTCLIPBOARD and before replying.
    pub fn clipboard_paint_request(&self) -> Option<u32> {
        self.sent_reply.as_ref().filter(|reply| !reply.replied && reply.clipboard_paint).map(|reply| reply.token)
    }

    fn enqueue_message(&mut self, message: Message, source: QueueSource) -> Result<(), Error> {
        self.enqueue_message_with_reservation(message, source, false)
    }

    fn enqueue_message_with_reservation(
        &mut self, message: Message, source: QueueSource, reserved: bool,
    ) -> Result<(), Error> {
        if message.id == WM_QUIT && !source.is_posted() {
            return Err(Error::InvalidParameter);
        }
        if let Some(handle) = message.window {
            self.window(handle)?;
        }
        if !is_application_post(message, source) && !self.system_modal_allows_message(message) {
            return Ok(());
        }
        if source == QueueSource::PointerMotion {
            self.pending_pointer_motion = Some(message);
            self.new_message = true;
            return Ok(());
        }
        let posted = source.is_posted();
        if !posted {
            if let Some(last) = self.queue[..self.queue_len].iter_mut().rev().flatten()
                .find(|entry| !entry.source.is_posted())
            {
                if source == QueueSource::KeyRepeat && last.source == source && message.lparam & (1 << 30) != 0 {
                    let prior = &mut last.message;
                    if prior.window == message.window && prior.id == message.id
                        && prior.wparam == message.wparam && prior.modifiers == message.modifiers
                        && (prior.lparam ^ message.lparam) & 0x007f_0000 == 0
                    {
                        // OEM increments only the count word, preserving the first key's flags.
                        prior.lparam = (prior.lparam & !0xffff)
                            | i32::from((prior.lparam as u16).wrapping_add(message.lparam as u16));
                        self.new_message = true;
                        return Ok(());
                    }
                }
            }
        }
        let has_room = if posted {
            self.can_receive_posted_message()
        } else {
            self.flush_pending_pointer_motion();
            self.device_queue_has_slot()
        };
        if !has_room {
            return Err(Error::Capacity);
        }
        if posted && !reserved {
            self.reserve_local_post()?;
        }
        self.push_queue_record(message, source);
        self.new_message = true;
        Ok(())
    }

    fn push_queue_record(&mut self, message: Message, source: QueueSource) {
        self.queue[self.queue_len] = Some(QueuedMessage { message, source });
        self.queue_len += 1;
        self.posted_queue_len += usize::from(source.is_posted());
    }

    pub fn can_receive_device_message(&self) -> bool {
        self.queue_len - self.posted_queue_len + usize::from(self.pending_pointer_motion.is_some())
            < MAX_DEVICE_MESSAGE_QUEUE
    }

    fn device_queue_has_slot(&self) -> bool {
        self.queue_len - self.posted_queue_len < MAX_DEVICE_MESSAGE_QUEUE
    }

    fn flush_pending_pointer_motion(&mut self) {
        if self.device_queue_has_slot() {
            if let Some(raw) = self.pending_pointer_motion.filter(|motion| motion.window.is_none()) {
                self.pending_pointer_motion = None;
                if let Some(routed) = self.resolve_raw_motion(raw) {
                    self.pending_pointer_motion.get_or_insert(routed);
                }
            }
        }
        let Some(message) = self.pending_pointer_motion else { return };
        if message.window.is_none() {
            return;
        }
        if let Some(last) = self.queue[..self.queue_len].iter_mut().rev().flatten()
            .find(|entry| !entry.source.is_posted())
            .filter(|entry| entry.source == QueueSource::PointerMotion)
        {
            last.message = message;
            self.pending_pointer_motion = None;
        } else if self.device_queue_has_slot() {
            self.push_queue_record(message, QueueSource::PointerMotion);
            self.pending_pointer_motion = None;
        }
    }

    pub fn post_quit_message(&mut self, code: i32) {
        if self.quit.is_none() {
            self.quit = Some(PendingQuit {
                message: self.stamp_queue_message(Message::application(WM_QUIT, code as u32, 0)),
                observed: false,
            });
            self.new_message = true;
        }
    }

    /// Attempt to post the OEM system error notification, which always returns true.
    pub fn post_sys_error(&mut self, window: Option<WindowHandle>, code: u32) -> bool {
        let mut message = Message::application(WM_SYSTEMERROR, code, 0);
        message.window = window;
        let _ = self.post_message(message);
        true
    }

    /// Validate a queue selector before reading it or waiting for it.
    pub fn validate_message_filter(&self, filter: MessageFilter) -> Result<(), Error> {
        if let Some(window) = filter.window.filter(|&window| window != MessageFilter::APPLICATION_TARGET) {
            self.window(window)?;
        }
        Ok(())
    }

    /// Validate the OEM window selector before looking at the queue.
    pub fn peek_message_checked(&mut self, filter: MessageFilter, remove: bool) -> Result<Option<Message>, Error> {
        self.validate_message_filter(filter)?;
        Ok(self.peek_message_inner(filter, remove, true))
    }

    pub fn peek_message(&mut self, filter: MessageFilter, remove: bool) -> Option<Message> {
        self.peek_message_inner(filter, remove, false)
    }

    pub(crate) fn take_scroll_key_repeat(&mut self, window: WindowHandle, key: u32) -> ScrollKeyRepeat {
        let filter = MessageFilter::from_oem_bounds(None, WM_KEYDOWN, WM_KEYUP);
        let Some((next, _)) = self.read_queue(filter, QueueRead::Probe, true) else { return ScrollKeyRepeat::Empty; };
        if next.id != WM_KEYDOWN || next.wparam != key || next.window != Some(window) {
            return ScrollKeyRepeat::Blocked;
        }
        // Run WH_GETMESSAGE only after removing the record we matched.
        self.peek_message_inner(filter, true, true);
        ScrollKeyRepeat::Taken(next)
    }

    fn peek_message_inner(&mut self, filter: MessageFilter, remove: bool, oem: bool) -> Option<Message> {
        self.new_message = false;
        let mode = if remove { QueueRead::Remove } else { QueueRead::Peek };
        let (mut message, pointer_stamp) = self.read_queue(filter, mode, oem)?;
        let synthesized_quit = pointer_stamp.is_none();
        if synthesized_quit && (!remove || oem) {
            if let Some(quit) = &mut self.quit {
                quit.observed = true;
            }
        }
        // OEM synthesizes WM_QUIT without copying a queue record into the last-message fields.
        if !(oem && synthesized_quit) {
            self.last_message_time = if self.get_timer_resolution() == OEM_TIMER_RESOLUTION_US {
                let tick = self.oem_tick_at(message.time_us);
                Self::oem_time_from_tick(tick)
            } else {
                message.time
            };
            self.last_message_pos = pointer_stamp.unwrap_or(message.screen_point);
        }
        if let Some(hook) = self.hook_slots[WH_GETMESSAGE as usize] {
            hook(self, &mut message, 0);
        }
        Some(message)
    }

    fn read_queue(&mut self, filter: MessageFilter, mode: QueueRead, oem: bool) -> Option<(Message, Option<Point>)> {
        let remove = mode == QueueRead::Remove;
        let queue = &self.queue[..self.queue_len];
        if let Some(quit) = self.quit.filter(|quit| {
            quit.observed || self.posted_queue_len == 0
        }) {
            if remove && !oem {
                self.quit = None;
            }
            return Some((quit.message, None));
        }
        // OEM GetMessage2 searches the task's posts before routing hardware input.
        let mut matches = queue.iter().enumerate().filter_map(|(index, entry)| {
            entry.filter(|entry| self.matches(entry.message, filter))
                .map(|entry| (index, entry.source))
        });
        let index = matches.clone().find(|&(_, source)| source.is_posted())
            .or_else(|| matches.next()).map(|(index, _)| index);
        if let Some(index) = index {
            let entry = self.queue[index]?;
            if remove {
                self.queue.copy_within(index + 1..self.queue_len, index);
                self.queue_len -= 1;
                self.queue[self.queue_len] = None;
                if entry.source.is_posted() {
                    self.posted_queue_len -= 1;
                    let _ = self.sync_session_posted_queue();
                }
            }
            let mut message = entry.message;
            if entry.source == QueueSource::PostedPointer {
                self.decode_posted_pointer(&mut message);
            }
            return Some((message, Some(entry.message.screen_point)));
        }
        if self.device_queue_has_slot() {
            if let Some(message) = self.read_pending_pointer_motion(filter, mode, oem) {
                return Some((message, Some(message.screen_point)));
            }
        } else if oem && mode != QueueRead::Probe && filter.includes_id(WM_MOUSEMOVE) {
            // USER 01:53C7 clears the raw motion flag before the ring insertion.
            if self.pending_pointer_motion.take().is_some() {
                if let Some(beep) = self.message_beep {
                    beep(1);
                }
            }
        }
        if let Some(message) = self.paint_message(filter) {
            let message = self.stamp_queue_message(message);
            return Some((message, Some(message.screen_point)));
        }
        let ready = |entry: &Option<Timer>| {
            entry.is_some_and(|timer| {
                timer.expired && self.matches(timer_message(timer), filter)
            })
        };
        let index = self.timers.iter().rposition(ready)?;
        if let Some(session) = self.timer_session {
            let process = (session.process)().ok()?;
            if self.timers[index]?.session_owner.is_some_and(|owner| owner.process != process) {
                self.discard_inherited_timers(process);
                return None;
            }
        }
        let timer = self.timers[index].as_mut().unwrap();
        let message = timer_message(*timer);
        if remove {
            timer.expired = false;
        }
        let message = self.stamp_queue_message(message);
        Some((message, Some(message.screen_point)))
    }

    fn decode_posted_pointer(&self, message: &mut Message) {
        let point = Point::new(i32::from(message.lparam as i16), i32::from((message.lparam >> 16) as i16));
        let client = (WM_MOUSEMOVE..=WM_MBUTTONDBLCLK).contains(&message.id);
        if client {
            message.client_point = point;
            message.modifiers.shift = message.wparam & 0x0004 != 0;
            message.modifiers.control = message.wparam & 0x0008 != 0;
        } else {
            message.screen_point = point;
        }
        let Some(bounds) = message.window.and_then(|window| self.client_screen_rect(window).ok()) else {
            return;
        };
        if client {
            message.screen_point = Point::new(bounds.left.saturating_add(point.x), bounds.top.saturating_add(point.y));
        } else {
            message.client_point = Point::new(point.x.saturating_sub(bounds.left), point.y.saturating_sub(bounds.top));
        }
    }

    fn read_pending_pointer_motion(&mut self, filter: MessageFilter, mode: QueueRead, oem: bool) -> Option<Message> {
        let pending = self.pending_pointer_motion?;
        if pending.window.is_some() {
            if !self.matches(pending, filter) {
                return None;
            }
            if mode != QueueRead::Probe {
                self.pending_pointer_motion = None;
            }
            if mode == QueueRead::Peek {
                self.push_queue_record(pending, QueueSource::PointerMotion);
            }
            return Some(pending);
        }
        if !(filter.includes_id(WM_MOUSEMOVE) || !oem && filter.includes_id(WM_NCMOUSEMOVE)) {
            return None;
        }
        if mode == QueueRead::Probe {
            return Some(pending);
        }
        self.pending_pointer_motion = None;
        let message = self.resolve_raw_motion(pending)?;
        let matched = self.matches(message, filter);
        if !matched || mode == QueueRead::Peek {
            if !self.device_queue_has_slot() {
                self.pending_pointer_motion.get_or_insert(message);
                return None;
            }
            self.push_queue_record(message, QueueSource::PointerMotion);
        }
        matched.then_some(message)
    }

    /// Screen coordinates attached to the last message returned by GetMessage
    /// or PeekMessage, including a successful peek without removal.
    pub fn get_message_pos(&self) -> Point {
        self.last_message_pos
    }

    /// Timestamp of the last message read, in the selected USER clock profile.
    pub fn get_message_time(&self) -> u32 {
        self.last_message_time
    }

    /// Wait for new queue activity without consuming its message or changing
    /// the last-read metadata. Peeking acknowledges the existing activity.
    /// Returns false if the input port closes before new activity arrives.
    pub fn wait_message<E>(
        &mut self,
        mut wait: impl FnMut(&mut Self) -> Result<bool, E>,
    ) -> Result<bool, E> {
        while !self.new_message || self.read_queue(MessageFilter::default(), QueueRead::Probe, false).is_none() {
            let _ = self.sync_session_top_level();
            if !wait(self)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Wait using the application's input port when there is no local message.
    /// The port returns false when it has closed and true when observation can
    /// resume. A timer port should call advance_time before returning.
    pub fn get_message<E>(
        &mut self,
        filter: MessageFilter,
        wait: impl FnMut(&mut Self) -> Result<bool, E>,
    ) -> Result<Option<Message>, E> {
        self.get_message_with(filter, wait, |user, filter| Ok(user.peek_message(filter, true)))
    }

    /// Validate the OEM selector before reading, including after each wakeup.
    pub fn get_message_checked<E: From<Error>>(
        &mut self,
        filter: MessageFilter,
        wait: impl FnMut(&mut Self) -> Result<bool, E>,
    ) -> Result<Option<Message>, E> {
        self.get_message_with(filter, wait, |user, filter| {
            user.peek_message_checked(filter, true).map_err(E::from)
        })
    }

    fn get_message_with<E>(
        &mut self,
        filter: MessageFilter,
        mut wait: impl FnMut(&mut Self) -> Result<bool, E>,
        read: impl Fn(&mut Self, MessageFilter) -> Result<Option<Message>, E>,
    ) -> Result<Option<Message>, E> {
        loop {
            if let Some(message) = read(self, filter)? {
                return Ok(Some(message));
            }
            let _ = self.sync_session_top_level();
            if !wait(self)? {
                return Ok(None);
            }
        }
    }

    /// USER.404 runs a tracking procedure while its window owns capture.
    /// Flag 2 limits dequeue to mouse input, with keyboard input added by flag 1.
    /// Native callbacks use one calling convention for both OEM pointer forms.
    pub fn track_capture<E: From<Error>>(
        &mut self,
        initial: Message,
        mode: u32,
        flags: u32,
        mut track: impl FnMut(&mut Self, Message),
        mut wait: impl FnMut(&mut Self) -> Result<bool, E>,
        mut dispatch: impl FnMut(&mut Self, Message) -> Result<(), E>,
    ) -> Result<(), E> {
        let window = initial.window.ok_or(Error::InvalidWindow)?;
        self.set_capture_mode(Some(window), mode)?;
        track(self, initial);
        while self.tracking_owns_capture(window)? {
            let next = if flags & 2 == 0 {
                self.peek_message(MessageFilter::default(), true)
            } else {
                let range = |first, last| MessageFilter { window: None, range: Some((first, last)) };
                self.peek_message(range(WM_MOUSEMOVE, WM_MBUTTONDBLCLK), true).or_else(|| {
                    if flags & 1 != 0 {
                        self.peek_message(range(WM_KEYDOWN, WM_SYSDEADCHAR), true)
                    } else {
                        None
                    }
                })
            };
            let Some(mut message) = next else {
                let _ = self.sync_session_top_level();
                if self.get_capture() != Some(window) || !wait(self)? {
                    break;
                }
                continue;
            };
            if message.id == WM_QUIT {
                break;
            }
            if (message.window == Some(window) && (0x0200..=0x02ff).contains(&message.id))
                || (WM_KEYDOWN..=WM_SYSDEADCHAR).contains(&message.id)
            {
                message.window = Some(window);
                message.id = normalize_system_key_message(message.id, message.lparam);
                track(self, message);
            } else {
                self.translate_queued_key(&message);
                dispatch(self, message)?;
            }
        }
        Ok(())
    }

    /// State last received from the input adapter, indexed by the OEM virtual
    /// key byte. A negative value means pressed, bit zero is the toggle bit.
    pub fn get_key_state(&self, virtual_key: u32) -> i32 {
        i32::from(self.key_states[virtual_key as u8 as usize] as i8)
    }

    pub(crate) fn record_key_state(&mut self, virtual_key: u32, pressed: bool) {
        let state = &mut self.key_states[virtual_key as u8 as usize];
        if pressed {
            if *state & KEY_DOWN == 0 {
                *state ^= KEY_TOGGLED;
            }
            *state |= KEY_DOWN;
        } else {
            *state &= !KEY_DOWN;
        }
        // OEM 01:557e checks these four high bits after the hardware state update.
        if !self.credits_open && [0x1b, 0x12, VK_SHIFT, 0x0d].iter().all(|&key| self.get_key_state(key) < 0) {
            self.credits_requested = true;
        }
    }

    pub fn post_key(&mut self, virtual_key: u32, pressed: bool) -> Result<(), Error> {
        self.post_key_with_modifiers(virtual_key, pressed, crate::KeyModifiers::default())
    }

    /// Whether physical keyboard and pointing-device input is being accepted.
    pub fn oem_input_enabled(&self) -> bool {
        !self.oem_layer_suspended
    }

    pub(crate) fn reset_oem_input(&mut self) {
        self.credits_requested = false;
        for state in &mut self.key_states {
            *state &= !KEY_DOWN;
        }
        self.control_scan = 0x80;
        self.alt_scan = 0x80;
        self.mouse_click = None;
        self.record_mouse_buttons(0, crate::KeyModifiers::default());
    }

    /// Restore the BIOS-style modifier and lock bits without posting input messages.
    pub fn restore_oem_keyboard_state(&mut self, flags: u8) {
        self.key_states.fill(0);
        for (key, bit, state) in [
            (0x10, 0x03, KEY_DOWN), (0x11, 0x04, KEY_DOWN), (0x12, 0x08, KEY_DOWN),
            (0x91, 0x10, KEY_TOGGLED), (0x90, 0x20, KEY_TOGGLED), (0x14, 0x40, KEY_TOGGLED),
        ] {
            if flags & bit != 0 {
                self.key_states[key] = state;
            }
        }
        self.control_scan = u32::from(flags & 0x04 == 0) << 7;
        self.alt_scan = u32::from(flags & 0x08 == 0) << 7;
        self.cursor.modifiers.shift = flags & 0x03 != 0;
        self.cursor.modifiers.control = flags & 0x04 != 0;
    }

    pub fn post_key_with_modifiers(
        &mut self,
        virtual_key: u32,
        pressed: bool,
        modifiers: crate::KeyModifiers,
    ) -> Result<(), Error> {
        let scan = if pressed { 0 } else { 0x80 };
        self.post_key_scan(virtual_key, scan, modifiers)
    }

    /// The low seven scan bits identify the physical key. Bit seven marks release.
    pub fn post_key_scan(
        &mut self,
        virtual_key: u32,
        scan: u32,
        modifiers: crate::KeyModifiers,
    ) -> Result<(), Error> {
        self.post_key_scan_at(None, virtual_key, scan, modifiers, self.timer_now_us, 1, None)
    }

    /// Import a session key for the window focused when the service accepted it.
    pub fn receive_session_key(
        &mut self,
        target: crate::SessionWindow,
        virtual_key: u32,
        scan: u32,
        modifiers: crate::KeyModifiers,
        time: u32,
    ) -> Result<(), Error> {
        self.receive_session_key_at(target, virtual_key, scan, modifiers, self.expand_message_time(time))
    }

    pub fn receive_session_key_at(
        &mut self, target: crate::SessionWindow, virtual_key: u32, scan: u32,
        modifiers: crate::KeyModifiers, time_us: u64,
    ) -> Result<(), Error> {
        self.receive_session_key_repeat_at(target, virtual_key, scan, modifiers, time_us, 1, None)
    }

    pub fn receive_session_key_repeat_at(
        &mut self, target: crate::SessionWindow, virtual_key: u32, scan: u32,
        modifiers: crate::KeyModifiers, time_us: u64, repeat_count: u16,
        hardware_context: Option<HardwareKeyContext>,
    ) -> Result<(), Error> {
        let target = self.session_handle(target)?;
        self.check_focus_target(Some(target))?;
        self.post_key_scan_at(Some(target), virtual_key, scan, modifiers, time_us, repeat_count, hardware_context)
    }

    fn post_key_scan_at(
        &mut self,
        target: Option<WindowHandle>,
        virtual_key: u32,
        scan: u32,
        modifiers: crate::KeyModifiers,
        time_us: u64,
        repeat_count: u16,
        hardware_context: Option<HardwareKeyContext>,
    ) -> Result<(), Error> {
        if scan > 0xff {
            return Err(Error::InvalidParameter);
        }
        if !self.oem_input_enabled() {
            return Ok(());
        }
        const VK_CONTROL: u32 = 0x11;
        const VK_MENU: u32 = 0x12;
        let pressed = scan & 0x80 == 0;
        let previous = hardware_context.and_then(|context| context.previous_key_down)
            .unwrap_or_else(|| self.get_key_state(virtual_key) < 0);
        let previous_control = hardware_context.map_or_else(
            || self.get_key_state(VK_CONTROL) < 0, |context| context.control_down,
        );
        let previous_alt = hardware_context.map_or_else(
            || self.get_key_state(VK_MENU) < 0, |context| context.alt_down,
        );
        let modifiers = crate::KeyModifiers {
            control: modifiers.control || virtual_key != VK_CONTROL
                && hardware_context.is_some_and(|context| context.control_down),
            ..modifiers
        };
        let system = virtual_key != VK_CONTROL
            && (virtual_key == VK_MENU || previous_alt)
            && !modifiers.control
            && !previous_control;
        let id = match (system, pressed) {
            (true, true) => WM_SYSKEYDOWN,
            (true, false) => WM_SYSKEYUP,
            (false, true) => WM_KEYDOWN,
            (false, false) => WM_KEYUP,
        };
        let context = if previous_alt { ALT_CONTEXT } else { 0 };
        let key_data = i32::from(repeat_count) | ((scan as i32 & 0x7f) << 16) | context
            | (i32::from(previous) << 30) | (i32::from(!pressed) << 31);
        let mut sample = self.stamp(Message::application(id, virtual_key, key_data));
        sample.modifiers = modifiers;
        sample.set_timestamp(time_us);
        let consumed = self.hook_slots[WH_KEYBOARD as usize].is_some_and(|hook| {
            let mut observed = sample;
            hook(self, &mut observed, 0)
        });
        self.record_input_sample(sample);
        self.record_key_state(virtual_key, pressed);
        if virtual_key == VK_SHIFT && !pressed {
            self.cursor.modifiers.shift = false;
            let _ = self.hide_icon_name();
        }
        match virtual_key {
            VK_CONTROL => self.control_scan = scan,
            VK_MENU => self.alt_scan = scan,
            _ => {}
        }
        if consumed {
            return Ok(());
        }
        let Some(window) = self.keyboard_target(target) else {
            return Ok(());
        };
        let source = if pressed { QueueSource::KeyRepeat } else { QueueSource::Input };
        self.enqueue_message(Message { window: Some(window), ..sample }, source)
    }

    pub fn control_key_scan(&self) -> u32 {
        self.control_scan
    }

    pub fn alt_key_scan(&self) -> u32 {
        self.alt_scan
    }

    /// Text comes from the platform's input method as a 32-bit character.
    pub fn post_character(&mut self, character: char) -> Result<(), Error> {
        if !self.oem_input_enabled() {
            return Ok(());
        }
        if let Some(window) = self.keyboard_target(None) {
            let message = self.stamp(Message::window(window, WM_CHAR, character as u32, 0));
            self.enqueue_message(message, QueueSource::Input)?;
        }
        Ok(())
    }

    fn keyboard_target(&self, target: Option<WindowHandle>) -> Option<WindowHandle> {
        self.menu_popup
            .map(|popup| popup.window)
            .or_else(|| self.window_move.map(|tracking| tracking.window))
            .or(target)
            .or(self.focus)
    }

    /// Install a layout for the dialog dispatcher. Leave it unset when the
    /// input adapter supplies separate character events.
    pub fn set_keyboard_layout(&mut self, layout: Option<KeyboardLayout>) -> Option<KeyboardLayout> {
        core::mem::replace(&mut self.keyboard_layout, layout)
    }

    pub(crate) fn translate_queued_key(&mut self, message: &Message) {
        if let Some(layout) = self.keyboard_layout {
            // A full character queue must not swallow the original key.
            let _ = self.translate_message_with_layout(message, layout);
        }
    }

    /// Ask the platform keyboard map to translate the original key message,
    /// then queue a separate character for that same destination.
    pub fn translate_message(
        &mut self,
        message: &Message,
        translate: impl FnOnce(u32, i32) -> Option<char>,
    ) -> Result<bool, Error> {
        self.translate_message_with_layout(message, |key| match translate(key.wparam, key.lparam) {
            Some(character) => KeyTranslation::Character(character),
            None => KeyTranslation::Characters(&[]),
        })
    }

    pub fn translate_message_with_layout<'a>(
        &mut self,
        message: &Message,
        translate: impl FnOnce(&Message) -> KeyTranslation<'a>,
    ) -> Result<bool, Error> {
        let system = match message.id {
            WM_KEYDOWN | WM_KEYUP | WM_SYSKEYUP => false,
            WM_SYSKEYDOWN => true,
            _ => return Ok(false),
        };
        let output = translate(message);
        let (characters, dead) = match &output {
            KeyTranslation::Character(character) => (core::slice::from_ref(character), false),
            KeyTranslation::Characters(chars) => (*chars, false),
            KeyTranslation::DeadCharacters(chars) => (*chars, true),
        };
        let id = match (system, dead) {
            (false, false) => WM_CHAR,
            (false, true) => WM_DEADCHAR,
            (true, false) => WM_SYSCHAR,
            (true, true) => WM_SYSDEADCHAR,
        };
        let mut translated = Message::application(id, 0, message.lparam);
        translated.window = message.window;
        if characters.len() > self.available_message_slots() as usize
            && self.system_modal_allows_message(translated)
        {
            return Err(Error::Capacity);
        }
        for &character in characters {
            translated.wparam = character as u32;
            self.post_message(translated)?;
        }
        Ok(true)
    }

    /// Swap the logical left and right buttons on input events and return the old setting.
    pub fn swap_mouse_button(&mut self, swap: bool) -> bool {
        if self.mouse_buttons_swapped != swap {
            self.mouse_click = None;
        }
        core::mem::replace(&mut self.mouse_buttons_swapped, swap)
    }

    /// Set the interval used by the next click sequence. Zero restores 500 ms.
    pub fn set_double_click_time(&mut self, millis: u32) {
        self.double_click_time = if millis == 0 {
            DEFAULT_DOUBLE_CLICK_TIME
        } else {
            millis
        };
    }

    pub fn get_double_click_time(&self) -> u32 {
        self.double_click_time
    }

    pub fn post_mouse(&mut self, id: u32, point: Point, buttons: u32) -> Result<(), Error> {
        self.post_mouse_with_modifiers(id, point, buttons, crate::KeyModifiers::default())
    }

    pub fn post_mouse_with_modifiers(
        &mut self,
        id: u32,
        point: Point,
        buttons: u32,
        modifiers: crate::KeyModifiers,
    ) -> Result<(), Error> {
        self.post_mouse_at_time(id, point, buttons, modifiers, self.timer_now_us)
    }

    pub fn receive_session_pointer(
        &mut self, id: u32, point: Point, buttons: u32, time: u32,
    ) -> Result<(), Error> {
        self.receive_session_pointer_at(id, point, buttons, self.expand_message_time(time))
    }

    pub fn receive_session_pointer_at(
        &mut self, id: u32, point: Point, buttons: u32, time_us: u64,
    ) -> Result<(), Error> {
        let modifiers = crate::KeyModifiers {
            shift: self.get_key_state(VK_SHIFT) < 0, control: self.get_key_state(0x11) < 0,
        };
        if id == WM_MOUSEMOVE {
            if self.oem_input_enabled() {
                let point = self.clip_mouse_point(point);
                self.cursor.position = point;
                self.cursor.routed_position = point;
                self.record_mouse_buttons(buttons, modifiers);
                let mut sample = Message::application(id, Self::mouse_button_mask(buttons, self.mouse_buttons_swapped), 0);
                sample.screen_point = point;
                sample.set_timestamp(time_us);
                sample.modifiers = modifiers;
                self.pending_pointer_motion = Some(sample);
                self.new_message = true;
            }
            return Ok(());
        }
        self.post_mouse_at_time(id, point, buttons, modifiers, time_us)
    }

    fn resolve_raw_motion(&mut self, sample: Message) -> Option<Message> {
        let point = sample.screen_point;
        let target = self.capture.map(|window| (window, HTCLIENT))
            .or_else(|| self.mouse_hit_at(point, sample.time_us));
        self.record_input_sample(sample);
        self.select_cursor_for_mouse(target.filter(|&(_, hit)| hit == HTCLIENT).map(|(window, _)| window), point);
        let (window, hit) = target?;
        if hit <= HTNOWHERE || !self.is_input_enabled(window) || !self.system_modal_allows(window) {
            return None;
        }
        self.mouse_message(sample, window, hit).ok()
    }

    /// Route an authenticated pointer offer, returning false when the target declined it.
    pub fn receive_session_pointer_for(
        &mut self, target: crate::SessionWindow, id: u32, point: Point, buttons: u32, time_us: u64,
    ) -> Result<bool, Error> {
        self.receive_session_pointer_offer(target, false, id, point, buttons, time_us, self.mouse_buttons_swapped)
    }

    /// Hit-test a session offer and report whether it consumed the sample.
    pub fn receive_session_pointer_offer(
        &mut self, target: crate::SessionWindow, subtree: bool, id: u32, point: Point, buttons: u32, time_us: u64,
        swapped: bool,
    ) -> Result<bool, Error> {
        let root = self.session_handle(target)?;
        if !self.oem_input_enabled() {
            return Ok(true);
        }
        let point = self.clip_mouse_point(point);
        self.cursor.position = point;
        let modifiers = crate::KeyModifiers { shift: false, control: self.get_key_state(0x11) < 0 };
        self.route_mouse_at_time(id, point, buttons, modifiers, true, time_us, Some((root, subtree, swapped)))
    }

    fn post_mouse_at_time(
        &mut self, id: u32, point: Point, buttons: u32, modifiers: crate::KeyModifiers, time_us: u64,
    ) -> Result<(), Error> {
        if !(WM_MOUSEMOVE..=WM_MBUTTONDBLCLK).contains(&id) {
            return Err(Error::InvalidParameter);
        }
        if !self.oem_input_enabled() {
            return Ok(());
        }
        let point = self.clip_mouse_point(point);
        self.cursor.position = point;
        self.route_mouse_at_time(id, point, buttons, modifiers, true, time_us, None).map(|_| ())
    }

    pub(crate) fn route_mouse_at(
        &mut self,
        id: u32,
        point: Point,
        buttons: u32,
        modifiers: crate::KeyModifiers,
        device_event: bool,
    ) -> Result<(), Error> {
        self.route_mouse_at_time(id, point, buttons, modifiers, device_event, self.timer_now_us, None).map(|_| ())
    }

    fn route_mouse_at_time(
        &mut self,
        mut id: u32,
        point: Point,
        buttons: u32,
        mut modifiers: crate::KeyModifiers,
        device_event: bool,
        time_us: u64,
        root: Option<(WindowHandle, bool, bool)>,
    ) -> Result<bool, Error> {
        if device_event && id != WM_MOUSEMOVE && self.pending_pointer_motion.is_some_and(|motion| motion.window.is_none()) {
            self.flush_pending_pointer_motion();
        }
        modifiers.shift |= self.get_key_state(VK_SHIFT) < 0;
        let physical_buttons = buttons;
        if root.is_none() {
            self.record_mouse_buttons(physical_buttons, modifiers);
        }
        let swapped = root.map_or(self.mouse_buttons_swapped, |(_, _, swapped)| swapped);
        if swapped {
            id = match id {
                WM_LBUTTONDOWN => WM_RBUTTONDOWN,
                WM_LBUTTONUP => WM_RBUTTONUP,
                WM_LBUTTONDBLCLK => WM_RBUTTONDBLCLK,
                WM_RBUTTONDOWN => WM_LBUTTONDOWN,
                WM_RBUTTONUP => WM_LBUTTONUP,
                WM_RBUTTONDBLCLK => WM_LBUTTONDBLCLK,
                _ => id,
            };
        }
        let buttons = Self::mouse_button_mask(buttons, swapped);
        let target = match self.capture {
            Some(window) => Some((window, HTCLIENT)),
            None => match root {
                Some((root, subtree, _)) => self.mouse_hit_at_session_target(root, subtree, point, time_us),
                None => self.mouse_hit_at(point, time_us),
            },
        };
        let delivered = target.filter(|&(window, hit)| {
            hit > HTNOWHERE && self.is_input_enabled(window) && self.system_modal_allows(window)
        });
        let blocked = root.is_some() && target.is_some_and(|(window, hit)| {
            hit == crate::HTERROR && self.window(window).is_ok_and(|node| !node.is_child_window())
        });
        if root.is_some() {
            if delivered.is_none() && !blocked {
                return Ok(false);
            }
            self.swap_mouse_button(swapped);
            self.record_mouse_buttons(physical_buttons, modifiers);
        }
        self.cursor.routed_position = point;
        let mut sample = Message::application(id, buttons, 0);
        sample.screen_point = point;
        sample.set_timestamp(time_us);
        sample.modifiers = modifiers;
        self.record_input_sample(sample);
        self.record_mouse_key_state(id);
        self.select_cursor_for_mouse(
            target
                .filter(|&(_, hit)| hit == HTCLIENT)
                .map(|(window, _)| window),
            point,
        );
        let Some((target, hit)) = delivered else {
            if id != WM_MOUSEMOVE {
                self.mouse_click = None;
            }
            return Ok(blocked);
        };
        let (id, click) = self.classify_mouse_click(target, hit, id, point);
        sample.id = id;
        let message = self.mouse_message(sample, target, hit)?;
        let source = match (device_event, id) {
            (true, WM_MOUSEMOVE) => QueueSource::PointerMotion,
            (true, _) => QueueSource::Input,
            (false, _) => QueueSource::Posted,
        };
        self.enqueue_message(message, source)?;
        self.mouse_click = click;
        self.clock_anchored |= click.is_some();
        Ok(true)
    }

    fn mouse_message(&self, mut sample: Message, target: WindowHandle, hit: i32) -> Result<Message, Error> {
        sample.window = Some(target);
        if hit == HTCLIENT {
            sample.client_point = self.screen_to_client(target, sample.screen_point)?;
        } else {
            sample.id = WM_NCMOUSEMOVE + (sample.id - WM_MOUSEMOVE);
            sample.wparam = hit as u32;
        }
        Ok(sample)
    }

    fn mouse_button_mask(buttons: u32, swapped: bool) -> u32 {
        if swapped {
            (buttons & !(MK_LBUTTON | MK_RBUTTON)) | ((buttons & MK_LBUTTON) << 1) | ((buttons & MK_RBUTTON) >> 1)
        } else {
            buttons
        }
    }

    fn record_mouse_key_state(&mut self, id: u32) {
        let key = match id {
            WM_LBUTTONDOWN..=WM_LBUTTONDBLCLK => VK_LBUTTON,
            WM_RBUTTONDOWN..=WM_RBUTTONDBLCLK => VK_RBUTTON,
            WM_MBUTTONDOWN..=WM_MBUTTONDBLCLK => VK_MBUTTON,
            _ => return,
        };
        let pressed = !matches!(id, WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP);
        self.record_key_state(key, pressed);
    }

    fn classify_mouse_click(
        &self,
        window: WindowHandle,
        hit: i32,
        id: u32,
        point: Point,
    ) -> (u32, Option<MouseClick>) {
        match id {
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN
                if hit != HTCLIENT
                    || (self.capture.is_some() && self.capture_mode == 1)
                    || self.receives_double_clicks(window) =>
            {
                if self.mouse_click.is_some_and(|click| {
                    let dx = i64::from(point.x) - i64::from(click.point.x);
                    let dy = i64::from(point.y) - i64::from(click.point.y);
                    click.window == window
                        && click.hit == hit
                        && click.down == id
                        && click.released
                        && (-4..4).contains(&dx)
                        && (-2..2).contains(&dy)
                }) {
                    (id + 2, None)
                } else {
                    (
                        id,
                        Some(MouseClick {
                            window,
                            hit,
                            down: id,
                            point,
                            remaining_ms: self.double_click_time,
                            released: false,
                        }),
                    )
                }
            }
            WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP => (
                id,
                self.mouse_click
                    .filter(|click| {
                        click.window == window && click.hit == hit && click.down + 1 == id
                    })
                    .map(|click| MouseClick {
                        released: true,
                        ..click
                    }),
            ),
            WM_MOUSEMOVE => (id, self.mouse_click),
            _ => (id, None),
        }
    }

    pub fn set_timer(
        &mut self,
        window: WindowHandle,
        id: u32,
        interval_ms: u32,
    ) -> Result<(), Error> {
        self.set_timer_with_proc(Some(window), id, interval_ms, None)
            .map(|_| ())
    }

    /// Arm an application timer. A windowless timer obtains an ID on allocation.
    pub fn set_timer_with_proc(
        &mut self,
        window: Option<WindowHandle>,
        id: u32,
        interval_ms: u32,
        procedure: Option<WindowProc>,
    ) -> Result<u32, Error> {
        if let Some(window) = window {
            self.window(window)?;
            if id == 0 {
                return Err(Error::InvalidParameter);
            }
        }
        self.arm_timer(TimerKind::Application, window, id, interval_ms, procedure)
    }

    pub fn set_system_timer(
        &mut self,
        window: Option<WindowHandle>,
        id: u32,
        interval_ms: u32,
        procedure: Option<WindowProc>,
    ) -> Result<u32, Error> {
        if let Some(window) = window {
            self.window(window)?;
            if id == 0 {
                return Err(Error::InvalidParameter);
            }
        }
        self.arm_timer(TimerKind::System, window, id, interval_ms, procedure)
    }

    /// USER.10 and USER.11 return the slot offset, or zero when their pool is full.
    pub fn set_timer_oem(
        &mut self,
        kind: TimerKind,
        window: Option<WindowHandle>,
        id: u32,
        interval_ms: u32,
        procedure: Option<WindowProc>,
    ) -> Result<u32, Error> {
        let id = if window.is_none() {
            TimerSlot::from_oem_offset(id).map_or(0, |slot| slot.index() + 1)
        } else {
            id
        };
        let slot = match self.set_timer2(kind, window, id, interval_ms, procedure) {
            Ok(slot) => slot,
            Err(Error::Capacity) => return Ok(0),
            Err(error) => return Err(error),
        };
        let offset = slot.oem_offset();
        if window.is_none() {
            self.timers[slot.index() as usize].as_mut().unwrap().message_id = offset;
        }
        Ok(offset)
    }

    /// Arm or replace a timer and return its table slot independently of its message ID.
    pub fn set_timer2(
        &mut self,
        kind: TimerKind,
        window: Option<WindowHandle>,
        id: u32,
        interval_ms: u32,
        procedure: Option<WindowProc>,
    ) -> Result<TimerSlot, Error> {
        if let Some(window) = window {
            self.window(window)?;
        }
        self.arm_timer_at(kind, window, id, interval_ms, procedure, self.timer_now_us)
            .map(|timer| timer.slot)
    }

    fn arm_timer(
        &mut self,
        kind: TimerKind,
        window: Option<WindowHandle>,
        id: u32,
        interval_ms: u32,
        procedure: Option<WindowProc>,
    ) -> Result<u32, Error> {
        self.arm_timer_at(kind, window, id, interval_ms, procedure, self.timer_now_us)
            .map(|timer| timer.id)
    }

    fn arm_timer_at(
        &mut self,
        kind: TimerKind,
        window: Option<WindowHandle>,
        id: u32,
        interval_ms: u32,
        procedure: Option<WindowProc>,
        now_us: u64,
    ) -> Result<ArmedTimer, Error> {
        if interval_ms > i32::MAX as u32 {
            return Err(Error::InvalidParameter);
        }
        let cadence = self.timer_cadence(interval_ms, now_us);
        let limit = match kind {
            TimerKind::Application => APPLICATION_TIMER_SLOTS,
            TimerKind::System => TIMER_SLOTS,
        };
        let session_owner = if self.timer_session.is_some() {
            let mut identity = self.session_window(window.unwrap_or(WindowHandle::DESKTOP))?;
            self.discard_inherited_timers(identity.process);
            if window.is_none() {
                identity.id = 0;
            }
            Some(identity)
        } else {
            None
        };
        let slots = &self.timers[..limit];
        let existing = slots
            .iter()
            .position(|entry| {
                entry.is_some_and(|timer| {
                    (timer.kind, timer.window, timer.id) == (kind, window, id)
                })
            });
        let index = if let (Some(session), Some(owner)) = (self.timer_session, session_owner) {
            Self::reserve_timer_slot(session, owner, kind, id, limit, existing)?
        } else {
            existing.or_else(|| slots.iter().position(Option::is_none)).ok_or(Error::Capacity)?
        };
        let id = if window.is_none() {
            index as u32 + 1
        } else {
            id
        };
        self.timers[index] = Some(Timer {
            window,
            kind,
            id,
            message_id: id,
            cadence,
            expired: false,
            procedure: procedure.map(TimerProc),
            session_owner,
        });
        self.clock_anchored = true;
        Ok(ArmedTimer { id, slot: TimerSlot(index as u32) })
    }

    fn reserve_timer_slot(
        session: TimerSession, owner: crate::SessionWindow, kind: TimerKind, id: u32,
        limit: usize, existing: Option<usize>,
    ) -> Result<usize, Error> {
        let register = |index: usize| {
            let id = if owner.id == 0 { index as u32 + 1 } else { id };
            (session.update)(TimerRegistration {
                owner, id, slot: index as u8, system: kind == TimerKind::System,
            }, true)
        };
        if let Some(index) = existing {
            return if register(index)? { Ok(index) } else { Err(Error::Capacity) };
        }
        for _ in 0..limit {
            let occupied = (session.occupied)()?;
            let index = (0..limit).find(|index| occupied & (1 << index) == 0)
                .ok_or(Error::Capacity)?;
            if register(index)? {
                return Ok(index);
            }
        }
        Err(Error::Capacity)
    }

    fn discard_inherited_timers(&mut self, process: u32) {
        for timer in &mut self.timers {
            if timer.and_then(|timer| timer.session_owner).is_some_and(|owner| owner.process != process) {
                *timer = None;
            }
        }
    }

    pub(crate) fn arm_caret_system_timer(&mut self, owner: WindowHandle, interval_ms: u32, now_us: u64) {
        self.cancel_caret_system_timer(owner);
        // OEM installs the caret even if its shared timer table is full.
        let _ = self.arm_timer_at(
            TimerKind::System, Some(owner), CARET_TIMER_ID, interval_ms,
            Some(Self::dispatch_caret_blink), now_us,
        );
    }

    pub(crate) fn cancel_caret_system_timer(&mut self, owner: WindowHandle) {
        let _ = self.cancel_timer(TimerKind::System, Some(owner), CARET_TIMER_ID);
    }

    pub(crate) fn caret_system_timer_timeout(&self, owner: WindowHandle) -> Option<u32> {
        self.timers.iter().flatten().find(|timer| {
            timer.kind == TimerKind::System && timer.window == Some(owner) && timer.id == CARET_TIMER_ID
        }).map(|timer| timer.cadence.remaining_ms(self.timer_now_us))
    }

    pub fn kill_timer(&mut self, window: WindowHandle, id: u32) -> Result<bool, Error> {
        self.kill_timer_for(Some(window), id)
    }

    pub fn kill_timer_for(
        &mut self,
        window: Option<WindowHandle>,
        id: u32,
    ) -> Result<bool, Error> {
        if let Some(window) = window {
            self.window(window)?;
        }
        if id == 0 { return Ok(false); }
        self.cancel_timer(TimerKind::Application, window, id)
    }

    pub fn kill_system_timer(
        &mut self,
        window: Option<WindowHandle>,
        id: u32,
    ) -> Result<bool, Error> {
        if let Some(window) = window {
            self.window(window)?;
        }
        if id == 0 { return Ok(false); }
        self.cancel_timer(TimerKind::System, window, id)
    }

    /// USER.12 and USER.182 return the OEM table boundary offset, or zero on a miss.
    pub fn kill_timer_oem(
        &mut self,
        kind: TimerKind,
        window: Option<WindowHandle>,
        id: u32,
    ) -> Result<u32, Error> {
        let id = if window.is_none() {
            let Some(slot) = TimerSlot::from_oem_offset(id) else { return Ok(0) };
            slot.index() + 1
        } else {
            id
        };
        self.kill_timer2(kind, window, id)
            .map(|limit| limit.map_or(0, |index| TimerSlot(index).oem_offset()))
    }

    /// Cancel a timer and read the resulting exclusive upper slot boundary.
    pub fn kill_timer2(
        &mut self,
        kind: TimerKind,
        window: Option<WindowHandle>,
        id: u32,
    ) -> Result<Option<u32>, Error> {
        if let Some(window) = window {
            self.window(window)?;
        }
        let Some(index) = self.timer_to_cancel(kind, window, id)? else {
            return Ok(None);
        };
        if let (Some(session), Some(timer)) = (self.timer_session, self.timer_registration(index)) {
            return (session.cancel)(timer, &mut || self.timers[index] = None);
        }
        self.timers[index] = None;
        Ok(Some(self.local_timer_slot_limit()))
    }

    fn cancel_timer(
        &mut self,
        kind: TimerKind,
        window: Option<WindowHandle>,
        id: u32,
    ) -> Result<bool, Error> {
        let Some(index) = self.timer_to_cancel(kind, window, id)? else {
            return Ok(false);
        };
        self.release_timer_slot(index)?;
        self.timers[index] = None;
        Ok(true)
    }

    fn timer_to_cancel(
        &mut self,
        kind: TimerKind,
        window: Option<WindowHandle>,
        id: u32,
    ) -> Result<Option<usize>, Error> {
        if let Some(session) = self.timer_session {
            self.discard_inherited_timers((session.process)()?);
        }
        Ok(self.timers.iter().position(|entry| {
            entry.is_some_and(|timer| {
                (timer.kind, timer.window, timer.id) == (kind, window, id)
            })
        }))
    }

    fn timer_registration(&self, index: usize) -> Option<TimerRegistration> {
        let timer = self.timers[index]?;
        Some(TimerRegistration {
            owner: timer.session_owner?, id: timer.id, slot: index as u8,
            system: timer.kind == TimerKind::System,
        })
    }

    fn release_timer_slot(&self, index: usize) -> Result<(), Error> {
        if let (Some(session), Some(timer)) = (self.timer_session, self.timer_registration(index)) {
            (session.update)(timer, false)?;
        }
        Ok(())
    }

    pub(crate) fn release_session_timers(&self) {
        if self.timer_session.is_some() {
            for index in 0..TIMER_SLOTS {
                let _ = self.release_timer_slot(index);
            }
        }
    }

    pub(crate) fn timer_callback_belongs_to_process(&self, message: Message) -> bool {
        message.timer_process.is_none_or(|owner| {
            self.timer_session.is_some_and(|session| (session.process)() == Ok(owner))
        })
    }

    /// One past the highest occupied timer slot (OEM USER data ordinal 439).
    pub fn timer_slot_limit(&self) -> u32 {
        self.read_timer_slot_limit().unwrap_or_else(|_| self.local_timer_slot_limit())
    }

    fn read_timer_slot_limit(&self) -> Result<u32, Error> {
        let Some(session) = self.timer_session else { return Ok(self.local_timer_slot_limit()) };
        (session.occupied)().map(|occupied| u32::BITS - occupied.leading_zeros())
    }

    fn local_timer_slot_limit(&self) -> u32 {
        self.timers.iter().rposition(Option::is_some).map_or(0, |i| i as u32 + 1)
    }

    /// Process one native timer quantum, including normal and system timers.
    pub fn timer_tick(&mut self) -> Result<(), Error> {
        let resolution_us = u64::from(self.get_timer_resolution());
        let elapsed_us = resolution_us - self.timer_now_us % resolution_us;
        self.advance_monotonic_time(self.timer_now_us.wrapping_add(elapsed_us))
    }

    /// Delay in milliseconds until the next TIMER or caret wakeup.
    pub fn next_timer_timeout(&self) -> Option<u32> {
        if self.oem_layer_suspended {
            return None;
        }
        self.timers
            .iter()
            .flatten()
            .map(|timer| timer.cadence.remaining_ms(self.timer_now_us))
            .chain(self.caret_blink_timeout())
            .min()
    }

    /// USER timer quantum in microseconds for this instance.
    pub const fn get_timer_resolution(&self) -> u32 {
        self.timer_resolution_us
    }

    pub(crate) fn timer_cadence(&self, interval_ms: u32, now_us: u64) -> TimerCadence {
        TimerCadence::new(now_us, interval_ms, self.get_timer_resolution())
    }

    /// Advance a monotonic millisecond counter, allowing u32 wraparound.
    /// The first sample can use any epoch before a timer or caret is armed.
    pub fn advance_time(&mut self, now: u32) -> Result<(), Error> {
        let elapsed = now.wrapping_sub(self.now);
        self.advance_clock(now, self.timer_now_us.wrapping_add(u64::from(elapsed) * 1_000))
    }

    /// Sample the POSIX monotonic clock without discarding fractional milliseconds.
    pub fn advance_monotonic_time(&mut self, now_us: u64) -> Result<(), Error> {
        self.advance_clock((now_us / 1_000) as u32, now_us)
    }

    /// Apply the graphical session's shared start time and a current clock sample.
    pub fn receive_session_timer_clock(&mut self, origin_us: u64, now_us: u64) -> Result<(), Error> {
        if self.get_timer_resolution() != OEM_TIMER_RESOLUTION_US || origin_us > now_us {
            return Err(Error::InvalidParameter);
        }
        self.advance_monotonic_time(now_us)?;
        self.oem_timer_origin_tick = origin_us / u64::from(OEM_TIMER_RESOLUTION_US);
        self.update_oem_tick_count(now_us);
        Ok(())
    }

    fn update_oem_tick_count(&mut self, now_us: u64) {
        self.oem_tick_count = self.oem_tick_at(now_us);
    }

    fn oem_tick_at(&self, now_us: u64) -> u32 {
        let current_tick = now_us / u64::from(OEM_TIMER_RESOLUTION_US);
        current_tick.saturating_sub(self.oem_timer_origin_tick) as u32
    }

    fn advance_clock(&mut self, now: u32, now_us: u64) -> Result<(), Error> {
        let elapsed = now.wrapping_sub(self.now);
        let elapsed_us = now_us.wrapping_sub(self.timer_now_us);
        if self.clock_anchored && (elapsed > i32::MAX as u32 || elapsed_us / 1_000 > i32::MAX as u64) {
            return Err(Error::InvalidParameter);
        }
        self.clock_anchored = true;
        self.now = now;
        self.timer_now_us = now_us;
        if self.get_timer_resolution() == OEM_TIMER_RESOLUTION_US {
            self.update_oem_tick_count(now_us);
        }
        self.mouse_click = self.mouse_click.and_then(|click| {
            Some(MouseClick {
                remaining_ms: click.remaining_ms.checked_sub(elapsed)?,
                ..click
            })
        });
        if self.oem_layer_suspended {
            for timer in self.timers.iter_mut().flatten() {
                timer.cadence.defer(elapsed_us);
            }
            self.defer_caret_blink(elapsed_us);
            return Ok(());
        }
        for timer in self.timers.iter_mut().flatten() {
            if timer.cadence.take_elapsed(now_us) != 0 {
                self.new_message |= !timer.expired;
                timer.expired = true;
            }
        }
        self.advance_caret_blink();
        Ok(())
    }

    /// Read the counter exported as data by OEM ordinal 417.
    pub fn tick_counter(&self) -> &u32 {
        if self.get_timer_resolution() == OEM_TIMER_RESOLUTION_US {
            &self.oem_tick_count
        } else {
            &self.now
        }
    }

    pub fn get_tick_count(&self) -> u32 {
        *self.tick_counter()
    }

    /// Return the OEM time estimate in milliseconds after sampling the clock.
    pub fn get_oem_current_time(&self) -> u32 {
        if self.get_timer_resolution() == OEM_TIMER_RESOLUTION_US {
            Self::oem_time_from_tick(self.get_tick_count())
        } else {
            self.get_tick_count() & 0xffff
        }
    }

    fn oem_time_from_tick(tick: u32) -> u32 {
        (tick & 0xffff) * ((OEM_TIMER_RESOLUTION_US + 500) / 1_000)
    }

    pub(crate) fn matches(&self, message: Message, filter: MessageFilter) -> bool {
        filter.includes_id(message.id) && filter.window.is_none_or(|window| {
                if window == MessageFilter::APPLICATION_TARGET {
                    return message.window.is_none();
                }
                message
                    .window
                    .is_some_and(|handle| handle == window || self.is_descendant(window, handle))
            })
    }

    pub(crate) fn discard_window_messages(&mut self, handle: WindowHandle) {
        self.retain_queued_messages(|_, message, _| message.window != Some(handle));
        for entry in &mut self.timers {
            if entry.is_some_and(|timer| timer.window == Some(handle)) {
                *entry = None;
            }
        }
    }

    pub(crate) fn discard_input_outside_system_modal(&mut self) {
        self.retain_queued_messages(|user, message, source| {
            is_application_post(message, source) || user.system_modal_allows_message(message)
        });
    }

    pub(crate) fn discard_session_input(&mut self) {
        self.retain_queued_messages(|_, message, source| is_application_post(message, source) || !is_input(message.id));
    }

    fn system_modal_allows_message(&self, message: Message) -> bool {
        !is_input(message.id)
            || self.system_modal.is_none()
            || message
                .window
                .is_some_and(|window| self.system_modal_allows(window))
    }

    fn retain_queued_messages(&mut self, retain: impl Fn(&Self, Message, QueueSource) -> bool) {
        let mut dest = 0;
        let mut posted = 0;
        for index in 0..self.queue_len {
            if let Some(entry) = self.queue[index].filter(|entry| retain(self, entry.message, entry.source)) {
                self.queue[dest] = Some(entry);
                dest += 1;
                posted += usize::from(entry.source.is_posted());
            }
        }
        self.queue[dest..self.queue_len].fill(None);
        self.queue_len = dest;
        if self.posted_queue_len != posted {
            self.posted_queue_len = posted;
            let _ = self.sync_session_posted_queue();
        }
        self.pending_pointer_motion = self.pending_pointer_motion.filter(|&message| retain(self, message, QueueSource::PointerMotion));
    }

    pub(crate) fn stamp(&self, mut message: Message) -> Message {
        message.set_timestamp(self.timer_now_us);
        message.screen_point = self.routed_mouse_position();
        message
    }

    fn stamp_queue_message(&self, message: Message) -> Message {
        let mut message = self.stamp(message);
        message.screen_point = self.queued_pointer_position();
        message
    }

    fn expand_message_time(&self, time: u32) -> u64 {
        let delta = time.wrapping_sub(self.now) as i32;
        (self.timer_now_us / 1_000).checked_add_signed(i64::from(delta))
            .and_then(|millis| millis.checked_mul(1_000))
            .unwrap_or(u64::from(time) * 1_000)
    }
}

pub(crate) fn is_input(id: u32) -> bool {
    (WM_KEYDOWN..=0x0109).contains(&id)
        || (WM_MOUSEMOVE..=WM_MBUTTONDBLCLK).contains(&id)
        || (WM_NCMOUSEMOVE..=WM_NCMBUTTONDBLCLK).contains(&id)
}

fn is_application_post(message: Message, source: QueueSource) -> bool {
    source.is_posted() && message.window.is_none()
}

fn timer_message(timer: Timer) -> Message {
    let id = match timer.kind {
        TimerKind::Application => WM_TIMER,
        TimerKind::System => WM_SYSTIMER,
    };
    let mut message = Message::application(id, timer.message_id, 0);
    message.window = timer.window;
    message.timer_proc = timer.procedure;
    message.timer_process = timer.session_owner.map(|owner| owner.process);
    message
}
