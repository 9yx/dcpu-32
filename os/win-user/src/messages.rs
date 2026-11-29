use crate::{Error, Point, User, WindowHandle, MAX_MESSAGE_QUEUE};

pub const WM_CREATE: u32 = 0x0001;
pub const WM_DESTROY: u32 = 0x0002;
pub const WM_MOVE: u32 = 0x0003;
pub const WM_SIZE: u32 = 0x0005;
pub const WM_ACTIVATE: u32 = 0x0006;
pub const WM_SETFOCUS: u32 = 0x0007;
pub const WM_KILLFOCUS: u32 = 0x0008;
pub const WM_ENABLE: u32 = 0x000a;
pub const WM_SETREDRAW: u32 = 0x000b;
pub const WM_GETTEXTLENGTH: u32 = 0x000e;
pub const WM_PAINT: u32 = 0x000f;
pub const WM_CLOSE: u32 = 0x0010;
pub const WM_QUIT: u32 = 0x0012;
pub const WM_SHOWWINDOW: u32 = 0x0018;
pub const WM_NCHITTEST: u32 = 0x0084;
pub const WM_GETDLGCODE: u32 = 0x0087;
pub const HTTRANSPARENT: i32 = -1;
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
pub const WM_MOUSEMOVE: u32 = 0x0200;
pub const WM_LBUTTONDOWN: u32 = 0x0201;
pub const WM_LBUTTONUP: u32 = 0x0202;
pub const WM_LBUTTONDBLCLK: u32 = 0x0203;
pub const WM_RBUTTONDOWN: u32 = 0x0204;
pub const WM_RBUTTONUP: u32 = 0x0205;
pub const WM_USER: u32 = 0x0400;
pub(crate) const CONTROL_REPEAT_TIMER: u32 = 0;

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
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct MessageFilter {
    /// When specified, accept messages addressed to this window or a child.
    pub window: Option<WindowHandle>,
    /// Inclusive message number bounds. Quit always passes the filter.
    pub range: Option<(u32, u32)>,
}

#[derive(Clone, Copy)]
pub(crate) struct Timer {
    window: WindowHandle,
    id: u32,
    interval: u32,
    deadline: u32,
    expired: bool,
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
        if message.id == WM_QUIT {
            return Err(Error::InvalidParameter);
        }
        if let Some(handle) = message.window {
            self.window(handle)?;
        }
        if self.queue_len == MAX_MESSAGE_QUEUE {
            return Err(Error::Capacity);
        }
        self.queue[self.queue_len] = Some(self.stamp(message));
        self.queue_len += 1;
        Ok(())
    }

    pub fn post_quit_message(&mut self, code: i32) {
        self.quit = Some(code);
    }

    pub fn peek_message(&mut self, filter: MessageFilter, remove: bool) -> Option<Message> {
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
        if let Some(code) = self.quit {
            if remove {
                self.quit = None;
            }
            return Some(self.stamp(Message::application(WM_QUIT, code as u32, 0)));
        }
        if let Some(message) = self.paint_message(filter) {
            return Some(self.stamp(message));
        }
        let index = self.timers.iter().position(|entry| {
            entry.is_some_and(|timer| timer.expired && self.matches(timer_message(timer), filter))
        })?;
        let timer = self.timers[index].as_mut().unwrap();
        let message = timer_message(*timer);
        if remove {
            timer.expired = false;
        }
        Some(self.stamp(message))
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

    pub fn post_key(&mut self, virtual_key: u32, pressed: bool) -> Result<(), Error> {
        self.post_key_with_modifiers(virtual_key, pressed, crate::KeyModifiers::default())
    }

    pub fn post_key_with_modifiers(
        &mut self,
        virtual_key: u32,
        pressed: bool,
        modifiers: crate::KeyModifiers,
    ) -> Result<(), Error> {
        let Some(window) = self.menu_popup.map(|popup| popup.window).or(self.focus) else {
            return Ok(());
        };
        let id = if pressed { WM_KEYDOWN } else { WM_KEYUP };
        let mut message = Message::window(window, id, virtual_key, 0);
        message.modifiers = modifiers;
        self.post_message(message)
    }

    /// Text comes from the platform's input method as a 32-bit character.
    pub fn post_character(&mut self, character: char) -> Result<(), Error> {
        if let Some(window) = self.menu_popup.map(|popup| popup.window).or(self.focus) {
            self.post_message(Message::window(window, WM_CHAR, character as u32, 0))?;
        }
        Ok(())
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

    pub fn get_cursor_pos(&self) -> Point {
        self.cursor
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
        if !matches!(
            id,
            WM_MOUSEMOVE
                | WM_LBUTTONDOWN
                | WM_LBUTTONUP
                | WM_LBUTTONDBLCLK
                | WM_RBUTTONDOWN
                | WM_RBUTTONUP
        ) {
            return Err(Error::InvalidParameter);
        }
        self.cursor = point;
        let target = self.capture.or_else(|| self.window_from_point(point));
        let Some(target) = target.filter(|&window| self.is_window_enabled(window)) else {
            return Ok(());
        };
        let mut message = Message::window(target, id, buttons, 0);
        message.client_point = self.screen_to_client(target, point)?;
        message.modifiers = modifiers;
        self.post_message(message)
    }

    pub fn set_timer(
        &mut self,
        window: WindowHandle,
        id: u32,
        interval_ms: u32,
    ) -> Result<(), Error> {
        if id == 0 {
            self.window(window)?;
            return Err(Error::InvalidParameter);
        }
        self.arm_window_timer(window, id, interval_ms)
    }

    pub(crate) fn arm_window_timer(
        &mut self,
        window: WindowHandle,
        id: u32,
        interval_ms: u32,
    ) -> Result<(), Error> {
        self.window(window)?;
        if interval_ms == 0 || interval_ms > i32::MAX as u32 {
            return Err(Error::InvalidParameter);
        }
        let index = self
            .timers
            .iter()
            .position(|entry| entry.is_some_and(|timer| timer.window == window && timer.id == id))
            .or_else(|| self.timers.iter().position(Option::is_none))
            .ok_or(Error::Capacity)?;
        self.timers[index] = Some(Timer {
            window,
            id,
            interval: interval_ms,
            deadline: self.now.wrapping_add(interval_ms),
            expired: false,
        });
        Ok(())
    }

    pub fn kill_timer(&mut self, window: WindowHandle, id: u32) -> Result<bool, Error> {
        if id == 0 {
            self.window(window)?;
            return Ok(false);
        }
        self.cancel_window_timer(window, id)
    }

    pub(crate) fn cancel_window_timer(
        &mut self,
        window: WindowHandle,
        id: u32,
    ) -> Result<bool, Error> {
        self.window(window)?;
        let Some(entry) = self
            .timers
            .iter_mut()
            .find(|entry| entry.is_some_and(|timer| timer.window == window && timer.id == id))
        else {
            return Ok(false);
        };
        *entry = None;
        Ok(true)
    }

    /// Advance a monotonic millisecond counter, allowing u32 wraparound.
    pub fn advance_time(&mut self, now: u32) -> Result<(), Error> {
        if now.wrapping_sub(self.now) > i32::MAX as u32 {
            return Err(Error::InvalidParameter);
        }
        self.now = now;
        for timer in self.timers.iter_mut().flatten() {
            let late = now.wrapping_sub(timer.deadline);
            if late <= i32::MAX as u32 {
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
        let mut dest = 0;
        for index in 0..self.queue_len {
            let entry = self.queue[index];
            if entry.is_some_and(|message| message.window != Some(handle)) {
                self.queue[dest] = entry;
                dest += 1;
            }
        }
        self.queue[dest..self.queue_len].fill(None);
        self.queue_len = dest;
        for entry in &mut self.timers {
            if entry.is_some_and(|timer| timer.window == handle) {
                *entry = None;
            }
        }
    }

    pub(crate) fn stamp(&self, mut message: Message) -> Message {
        message.time = self.now;
        message.screen_point = self.cursor;
        message
    }
}

fn timer_message(timer: Timer) -> Message {
    Message::window(timer.window, WM_TIMER, timer.id, 0)
}
