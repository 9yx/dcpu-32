use crate::{
    Error, Point, User, WindowHandle, WindowProc, APPLICATION_TIMER_SLOTS, MAX_MESSAGE_QUEUE,
};

pub const WM_CREATE: u32 = 0x0001;
pub const WM_DESTROY: u32 = 0x0002;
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
pub const WM_ENABLE: u32 = 0x000a;
pub const WM_SETREDRAW: u32 = 0x000b;
pub const WM_GETTEXTLENGTH: u32 = 0x000e;
pub const WM_PAINT: u32 = 0x000f;
pub const WM_CLOSE: u32 = 0x0010;
pub const WM_QUIT: u32 = 0x0012;
pub const WM_ERASEBKGND: u32 = 0x0014;
pub const WM_SYSCOLORCHANGE: u32 = 0x0015;
pub const WM_SHOWWINDOW: u32 = 0x0018;
pub const WM_CTLCOLOR: u32 = 0x0019;
pub const WM_NCHITTEST: u32 = 0x0084;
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
pub const WM_SYSKEYDOWN: u32 = 0x0104;
pub const WM_SYSCHAR: u32 = 0x0106;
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
pub const WM_RENDERFORMAT: u32 = 0x0305;
pub const WM_RENDERALLFORMATS: u32 = 0x0306;
pub const WM_DESTROYCLIPBOARD: u32 = 0x0307;
pub const WM_DRAWCLIPBOARD: u32 = 0x0308;
pub const WM_CHANGECBCHAIN: u32 = 0x030d;
pub const WM_USER: u32 = 0x0400;
pub(crate) const CONTROL_REPEAT_TIMER: u32 = 0;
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
    pub screen_point: Point,
    /// 32-bit client coordinates for mouse, move and size notifications.
    pub client_point: Point,
    /// Sender of a control notification. WM_COMMAND carries the control ID
    /// and notification code. WM_HSCROLL and WM_VSCROLL carry the request
    /// and signed thumb position.
    pub source_window: Option<WindowHandle>,
    pub modifiers: crate::KeyModifiers,
    /// Callback captured when USER returns a timer message.
    pub timer_proc: Option<TimerProc>,
}

impl Message {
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
            screen_point: Point::new(0, 0),
            client_point: Point::new(0, 0),
            source_window: None,
            modifiers: crate::KeyModifiers {
                shift: false,
                control: false,
            },
            timer_proc: None,
        }
    }
}

pub type SessionReplyPort = fn(u32, Result<i32, Error>) -> Result<bool, Error>;

pub(crate) struct SentReply {
    token: u32,
    send: SessionReplyPort,
    replied: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct MessageFilter {
    /// When specified, accept messages addressed to this window or a child.
    pub window: Option<WindowHandle>,
    /// Inclusive message number bounds. Quit always passes the filter.
    pub range: Option<(u32, u32)>,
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
    interval: u32,
    deadline: u32,
    expired: bool,
    procedure: Option<TimerProc>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TimerKind {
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

/// Read the clock port on demand and return wrapping milliseconds since boot.
/// The caller supplies the same boot clock that it uses to advance USER.
pub fn get_current_time<E>(boot_millis: impl FnOnce() -> Result<u64, E>) -> Result<u32, E> {
    boot_millis().map(|millis| millis as u32)
}

impl User {
    pub(crate) fn notify_control(&mut self, handle: WindowHandle, notification: i32) {
        if let Ok(window) = self.window(handle) {
            let Some(id) = window.control_id else {
                return;
            };
            let mut message = Message::window(window.parent, WM_COMMAND, id, notification);
            message.source_window = Some(handle);
            let _ = self.dispatch_message(self.stamp(message));
        }
    }

    pub fn send_message(
        &mut self,
        handle: WindowHandle,
        id: u32,
        wparam: u32,
        lparam: i32,
    ) -> Result<i32, Error> {
        self.dispatch_message(self.stamp(Message::window(handle, id, wparam, lparam)))
    }

    pub fn post_message(&mut self, message: Message) -> Result<(), Error> {
        self.enqueue_message(self.stamp(message))
    }

    pub fn can_receive_posted_message(&self) -> bool {
        self.queue_len < MAX_MESSAGE_QUEUE
    }

    pub fn receive_posted_message(
        &mut self,
        target: Option<crate::SessionWindow>,
        id: u32,
        wparam: u32,
        lparam: i32,
        time: u32,
    ) -> Result<(), Error> {
        let message = if let Some(target) = target {
            Message::window(self.session_handle(target)?, id, wparam, lparam)
        } else {
            Message::application(id, wparam, lparam)
        };
        let mut message = self.stamp(message);
        message.time = time;
        self.enqueue_message(message)
    }

    pub fn session_handle(&self, target: crate::SessionWindow) -> Result<WindowHandle, Error> {
        self.windows.iter().flatten()
            .find(|window| !window.destroying && window.session_window == Some(target))
            .map(|window| window.handle).ok_or(Error::InvalidWindow)
    }

    /// Call the destination procedure directly and return its result to the sender.
    pub fn dispatch_sent_message(
        &mut self, target: crate::SessionWindow, message: Message, token: u32, send: SessionReplyPort,
    ) -> Result<(), Error> {
        let window = match self.session_handle(target) {
            Ok(window) => window,
            Err(error) => return send(token, Err(error)).map(|_| ()),
        };
        let message = self.stamp(Message { window: Some(window), ..message });
        let previous = self.sent_reply.replace(SentReply { token, send, replied: false });
        let result = self.dispatch_message_inner(message);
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

    fn enqueue_message(&mut self, message: Message) -> Result<(), Error> {
        if message.id == WM_QUIT {
            return Err(Error::InvalidParameter);
        }
        if let Some(handle) = message.window {
            self.window(handle)?;
        }
        if !self.system_modal_allows_message(message) {
            return Ok(());
        }
        if self.queue_len == MAX_MESSAGE_QUEUE {
            return Err(Error::Capacity);
        }
        self.queue[self.queue_len] = Some(message);
        self.queue_len += 1;
        self.new_message = true;
        Ok(())
    }

    pub fn post_quit_message(&mut self, code: i32) {
        self.quit = Some(self.stamp(Message::application(WM_QUIT, code as u32, 0)));
        self.new_message = true;
    }

    pub fn peek_message(&mut self, filter: MessageFilter, remove: bool) -> Option<Message> {
        self.new_message = false;
        let message = self.read_queue(filter, remove)?;
        self.last_message_time = message.time;
        self.last_message_pos = message.screen_point;
        Some(message)
    }

    fn read_queue(&mut self, filter: MessageFilter, remove: bool) -> Option<Message> {
        if let Some(index) = self.queue[..self.queue_len]
            .iter()
            .position(|message| message.is_some_and(|message| self.matches(message, filter)))
        {
            let message = self.queue[index];
            if remove {
                self.queue.copy_within(index + 1..self.queue_len, index);
                self.queue_len -= 1;
                self.queue[self.queue_len] = None;
            }
            return message;
        }
        if let Some(message) = self.quit {
            if remove {
                self.quit = None;
            }
            return Some(message);
        }
        if let Some(message) = self.paint_message(filter) {
            return Some(self.stamp(message));
        }
        let index = self.timers.iter().rposition(|entry| {
            entry.is_some_and(|timer| {
                timer.expired && self.matches(timer_message(timer), filter)
            })
        })?;
        let timer = self.timers[index].as_mut().unwrap();
        let message = timer_message(*timer);
        if remove {
            timer.expired = false;
        }
        Some(self.stamp(message))
    }

    /// Screen coordinates attached to the last message returned by GetMessage
    /// or PeekMessage, including a successful peek without removal.
    pub fn get_message_pos(&self) -> Point {
        self.last_message_pos
    }

    /// Millisecond timestamp of the last message read from the queue.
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
        while !self.new_message || self.read_queue(MessageFilter::default(), false).is_none() {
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
        mut wait: impl FnMut(&mut Self) -> Result<bool, E>,
    ) -> Result<Option<Message>, E> {
        loop {
            if let Some(message) = self.peek_message(filter, true) {
                return Ok(Some(message));
            }
            if !wait(self)? {
                return Ok(None);
            }
        }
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
    }

    pub fn post_key(&mut self, virtual_key: u32, pressed: bool) -> Result<(), Error> {
        self.post_key_with_modifiers(virtual_key, pressed, crate::KeyModifiers::default())
    }

    pub fn post_key_with_modifiers(
        &mut self,
        virtual_key: u32,
        pressed: bool,
        modifiers: crate::KeyModifiers,
    ) -> Result<(), Error> {
        self.record_key_state(virtual_key, pressed);
        let Some(window) = self.keyboard_target() else {
            return Ok(());
        };
        let id = if pressed { WM_KEYDOWN } else { WM_KEYUP };
        let mut message = Message::window(window, id, virtual_key, 0);
        message.modifiers = modifiers;
        self.post_message(message)
    }

    /// Text comes from the platform's input method as a 32-bit character.
    pub fn post_character(&mut self, character: char) -> Result<(), Error> {
        if let Some(window) = self.keyboard_target() {
            self.post_message(Message::window(window, WM_CHAR, character as u32, 0))?;
        }
        Ok(())
    }

    fn keyboard_target(&self) -> Option<WindowHandle> {
        self.menu_popup
            .map(|popup| popup.window)
            .or_else(|| self.window_move.map(|tracking| tracking.window))
            .or(self.focus)
    }

    /// Ask the platform keyboard map to translate the original key message,
    /// then queue a separate character for that same destination.
    pub fn translate_message(
        &mut self,
        message: &Message,
        translate: impl FnOnce(u32, i32) -> Option<char>,
    ) -> Result<bool, Error> {
        if let Some(window) = message.window.filter(|_| message.id == WM_KEYDOWN) {
            if let Some(character) = translate(message.wparam, message.lparam) {
                self.post_message(Message::window(
                    window,
                    WM_CHAR,
                    character as u32,
                    message.lparam,
                ))?;
                return Ok(true);
            }
        }
        Ok(false)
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
        mut id: u32,
        point: Point,
        mut buttons: u32,
        modifiers: crate::KeyModifiers,
    ) -> Result<(), Error> {
        if !(WM_MOUSEMOVE..=WM_MBUTTONDBLCLK).contains(&id) {
            return Err(Error::InvalidParameter);
        }
        let point = self.record_mouse_position(point, buttons, modifiers);
        if self.mouse_buttons_swapped {
            id = match id {
                WM_LBUTTONDOWN => WM_RBUTTONDOWN,
                WM_LBUTTONUP => WM_RBUTTONUP,
                WM_LBUTTONDBLCLK => WM_RBUTTONDBLCLK,
                WM_RBUTTONDOWN => WM_LBUTTONDOWN,
                WM_RBUTTONUP => WM_LBUTTONUP,
                WM_RBUTTONDBLCLK => WM_LBUTTONDBLCLK,
                _ => id,
            };
            buttons = (buttons & !(MK_LBUTTON | MK_RBUTTON))
                | ((buttons & MK_LBUTTON) << 1)
                | ((buttons & MK_RBUTTON) >> 1);
        }
        self.record_mouse_key_state(id);
        let time = self.now;
        let target = match self.capture {
            Some(window) => Some((window, HTCLIENT)),
            None => self.mouse_hit_at(point, time),
        };
        self.select_cursor_for_mouse(
            target
                .filter(|&(_, hit)| hit == HTCLIENT)
                .map(|(window, _)| window),
            point,
        );
        let Some((target, hit)) = target.filter(|&(window, hit)| {
            hit > HTNOWHERE
                && self.is_window_enabled(window)
                && self.system_modal_allows(window)
        }) else {
            if id != WM_MOUSEMOVE {
                self.mouse_click = None;
            }
            return Ok(());
        };
        let (id, click) = self.classify_mouse_click(target, hit, id, point);
        let mut message = Message::window(target, id, buttons, 0);
        if hit == HTCLIENT {
            message.client_point = self.screen_to_client(target, point)?;
        } else {
            message.id = WM_NCMOUSEMOVE + (id - WM_MOUSEMOVE);
            message.wparam = hit as u32;
        }
        message.modifiers = modifiers;
        message.time = time;
        message.screen_point = point;
        self.enqueue_message(message)?;
        self.mouse_click = click;
        self.clock_anchored |= click.is_some();
        Ok(())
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
                if hit != HTCLIENT || self.receives_double_clicks(window) =>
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

    pub(crate) fn arm_window_timer(
        &mut self,
        window: WindowHandle,
        id: u32,
        interval_ms: u32,
    ) -> Result<(), Error> {
        self.window(window)?;
        self.arm_timer(TimerKind::Application, Some(window), id, interval_ms, None)
            .map(|_| ())
    }

    fn arm_timer(
        &mut self,
        kind: TimerKind,
        window: Option<WindowHandle>,
        id: u32,
        interval_ms: u32,
        procedure: Option<WindowProc>,
    ) -> Result<u32, Error> {
        if interval_ms > i32::MAX as u32 {
            return Err(Error::InvalidParameter);
        }
        let slots = match kind {
            TimerKind::Application => &mut self.timers[..APPLICATION_TIMER_SLOTS],
            TimerKind::System => &mut self.timers[..],
        };
        let index = slots
            .iter()
            .position(|entry| {
                entry.is_some_and(|timer| {
                    (timer.kind, timer.window, timer.id) == (kind, window, id)
                })
            })
            .or_else(|| slots.iter().position(Option::is_none))
            .ok_or(Error::Capacity)?;
        let id = if window.is_none() {
            index as u32 + 1
        } else {
            id
        };
        let interval_ms = interval_ms.max(1);
        slots[index] = Some(Timer {
            window,
            kind,
            id,
            interval: interval_ms,
            deadline: self.now.wrapping_add(interval_ms),
            expired: false,
            procedure: procedure.map(TimerProc),
        });
        self.clock_anchored = true;
        Ok(id)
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
        Ok(id != 0 && self.cancel_timer(TimerKind::Application, window, id))
    }

    pub fn kill_system_timer(
        &mut self,
        window: Option<WindowHandle>,
        id: u32,
    ) -> Result<bool, Error> {
        if let Some(window) = window {
            self.window(window)?;
        }
        Ok(id != 0 && self.cancel_timer(TimerKind::System, window, id))
    }

    pub(crate) fn cancel_window_timer(
        &mut self,
        window: WindowHandle,
        id: u32,
    ) -> Result<bool, Error> {
        self.window(window)?;
        Ok(self.cancel_timer(TimerKind::Application, Some(window), id))
    }

    fn cancel_timer(
        &mut self,
        kind: TimerKind,
        window: Option<WindowHandle>,
        id: u32,
    ) -> bool {
        let Some(entry) = self.timers.iter_mut().find(|entry| {
            entry.is_some_and(|timer| {
                (timer.kind, timer.window, timer.id) == (kind, window, id)
            })
        }) else {
            return false;
        };
        *entry = None;
        true
    }

    /// Delay in milliseconds until the next TIMER or caret wakeup.
    pub fn next_timer_timeout(&self) -> Option<u32> {
        self.timers
            .iter()
            .flatten()
            .map(|timer| timer.deadline.wrapping_sub(self.now))
            .chain(self.caret_blink_timeout())
            .min()
    }

    /// Native USER timer quantum in microseconds.
    pub const fn get_timer_resolution(&self) -> u32 {
        1_000
    }

    /// Advance a monotonic millisecond counter, allowing u32 wraparound.
    /// The first sample can use any epoch before a timer or caret is armed.
    pub fn advance_time(&mut self, now: u32) -> Result<(), Error> {
        let elapsed = now.wrapping_sub(self.now);
        if self.clock_anchored && elapsed > i32::MAX as u32 {
            return Err(Error::InvalidParameter);
        }
        self.clock_anchored = true;
        self.now = now;
        self.mouse_click = self.mouse_click.and_then(|click| {
            Some(MouseClick {
                remaining_ms: click.remaining_ms.checked_sub(elapsed)?,
                ..click
            })
        });
        for timer in self.timers.iter_mut().flatten() {
            let late = now.wrapping_sub(timer.deadline);
            if late <= i32::MAX as u32 {
                self.new_message |= !timer.expired;
                timer.expired = true;
                timer.deadline = now.wrapping_add(timer.interval - late % timer.interval);
            }
        }
        self.advance_caret_blink();
        Ok(())
    }

    pub fn get_tick_count(&self) -> u32 {
        self.now
    }

    pub(crate) fn matches(&self, message: Message, filter: MessageFilter) -> bool {
        filter
            .range
            .is_none_or(|(low, high)| (low..=high).contains(&message.id))
            && filter.window.is_none_or(|window| {
                message
                    .window
                    .is_some_and(|handle| handle == window || self.is_child(window, handle))
            })
    }

    pub(crate) fn discard_window_messages(&mut self, handle: WindowHandle) {
        self.retain_posted_messages(|_, message| message.window != Some(handle));
        for entry in &mut self.timers {
            if entry.is_some_and(|timer| timer.window == Some(handle)) {
                *entry = None;
            }
        }
    }

    pub(crate) fn discard_input_outside_system_modal(&mut self) {
        self.retain_posted_messages(Self::system_modal_allows_message);
    }

    fn system_modal_allows_message(&self, message: Message) -> bool {
        !is_input(message.id)
            || self.system_modal.is_none()
            || message
                .window
                .is_some_and(|window| self.system_modal_allows(window))
    }

    fn retain_posted_messages(&mut self, retain: impl Fn(&Self, Message) -> bool) {
        let mut dest = 0;
        for index in 0..self.queue_len {
            let entry = self.queue[index];
            if entry.is_some_and(|message| retain(self, message)) {
                self.queue[dest] = entry;
                dest += 1;
            }
        }
        self.queue[dest..self.queue_len].fill(None);
        self.queue_len = dest;
    }

    pub(crate) fn stamp(&self, mut message: Message) -> Message {
        message.time = self.now;
        message.screen_point = self.get_cursor_pos();
        message
    }
}

pub(crate) fn is_input(id: u32) -> bool {
    (WM_KEYDOWN..=0x0109).contains(&id)
        || (WM_MOUSEMOVE..=WM_MBUTTONDBLCLK).contains(&id)
        || (WM_NCMOUSEMOVE..=WM_NCMBUTTONDBLCLK).contains(&id)
}

fn timer_message(timer: Timer) -> Message {
    let id = match timer.kind {
        TimerKind::Application => WM_TIMER,
        TimerKind::System => WM_SYSTIMER,
    };
    let mut message = Message::application(id, timer.id, 0);
    message.window = timer.window;
    message.timer_proc = timer.procedure;
    message
}
