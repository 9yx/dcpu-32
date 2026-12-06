use crate::EAGAIN;
use crate::session_windows::MAX_WINDOWS;

pub const USER_KEYBOARD_PATH: &[u8] = b"/dev/userkbd";
pub const USER_KEYBOARD_STATE_PATH: &[u8] = b"/dev/userkbdstate";

pub const SESSION_KEY_BYTES: usize = 28;
const CAPACITY: usize = 30;
pub(crate) type PointerAttempts = [u32; MAX_WINDOWS.div_ceil(32)];
pub(crate) const NO_POINTER_ATTEMPTS: PointerAttempts = [0; MAX_WINDOWS.div_ceil(32)];

pub(crate) struct PhysicalKeyboard {
    held: u8,
    locks: u8,
    scans_down: [u32; 4],
    new_presses: [u32; 4],
    lone_scan: Option<u8>,
}

impl PhysicalKeyboard {
    pub(crate) const fn new() -> Self {
        Self { held: 0, locks: 0, scans_down: [0; 4], new_presses: [0; 4], lone_scan: None }
    }

    pub(crate) fn update(&mut self, virtual_key: u32, scan: u32) -> (bool, bool) {
        let code = (scan & 0x7f) as usize;
        let word = &mut self.scans_down[code / 32];
        let mask = 1 << (code % 32);
        let was_down = *word & mask != 0;
        let released = scan & 0x80 != 0;
        let lone = released && was_down && self.lone_scan == Some(code as u8);
        if released == was_down {
            self.lone_scan = (!released).then_some(code as u8);
        }
        if released {
            *word &= !mask;
        } else {
            *word |= mask;
            if !was_down { self.new_presses[code / 32] |= mask; }
        }
        let bit = match virtual_key {
            0x10 if scan & 0x7f == 0x36 => 1,
            0x10 => 2,
            0x11 => 4,
            0x12 => 8,
            0x91 => 0x10,
            0x90 => 0x20,
            0x14 => 0x40,
            _ => return (was_down, lone),
        };
        if released {
            self.held &= !bit;
        } else {
            self.locks ^= bit & 0x70 & !self.held;
            self.held |= bit;
        }
        (was_down, lone)
    }

    pub(crate) fn take_scan_state(&mut self, scan: usize) -> u16 {
        let Some(down) = self.scans_down.get(scan / 32) else { return 0; };
        let mask = 1 << (scan % 32);
        let presses = &mut self.new_presses[scan / 32];
        let pressed = *presses & mask != 0;
        *presses &= !mask;
        u16::from(*down & mask != 0) << 15 | u16::from(pressed)
    }

    pub(crate) fn bios_flags(&self) -> u8 {
        (self.held & 0x0f) | self.locks
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SessionKey {
    pub process: u32,
    pub window: u32,
    pub virtual_key: u32,
    pub scan: u32,
    pub modifiers: u32,
    pub time_us: u64,
}

impl SessionKey {
    const HARDWARE_CONTEXT: u32 = 1 << 2;
    const ALT_DOWN: u32 = 1 << 3;
    const CONTROL_DOWN: u32 = 1 << 4;
    const KEY_DOWN: u32 = 1 << 5;
    const KEY_STATE_PRESENT: u32 = 1 << 6;

    pub(crate) fn with_hardware_context(mut self, previous_flags: u8, was_down: bool) -> Self {
        self.modifiers |= Self::HARDWARE_CONTEXT | Self::KEY_STATE_PRESENT
            | u32::from(previous_flags & 0x08 != 0) * Self::ALT_DOWN
            | u32::from(previous_flags & 0x04 != 0) * Self::CONTROL_DOWN
            | u32::from(was_down) * Self::KEY_DOWN;
        self
    }

    /// Ctrl and Alt state immediately before the hardware event.
    pub fn hardware_context(self) -> Option<(bool, bool)> {
        (self.modifiers & Self::HARDWARE_CONTEXT != 0)
            .then_some((self.modifiers & Self::CONTROL_DOWN != 0, self.modifiers & Self::ALT_DOWN != 0))
    }

    pub fn previous_key_down(self) -> Option<bool> {
        (self.modifiers & Self::KEY_STATE_PRESENT != 0).then_some(self.modifiers & Self::KEY_DOWN != 0)
    }

    /// The upper word encodes the repeat count minus one. Older senders leave it zero.
    pub fn repeat_count(self) -> u16 {
        ((self.modifiers >> 16) as u16).wrapping_add(1)
    }

    fn append_repeat(&mut self, next: Self) -> bool {
        let context_change = match self.virtual_key {
            0x11 => Self::CONTROL_DOWN,
            0x12 => Self::ALT_DOWN,
            _ => 0,
        };
        if self.scan & 0x80 != 0
            || self.scan != next.scan
            || self.process != next.process
            || self.window != next.window
            || self.virtual_key != next.virtual_key
            || (self.modifiers ^ next.modifiers) & (0xffff & !(context_change | Self::KEY_DOWN)) != 0
        {
            return false;
        }
        self.modifiers = self.modifiers.wrapping_add(u32::from(next.repeat_count()) << 16);
        true
    }

    pub fn from_bytes(bytes: [u8; SESSION_KEY_BYTES]) -> Self {
        let [process, window, virtual_key, scan, modifiers] =
            core::array::from_fn(|index| u32::from_le_bytes(bytes[index * 4..index * 4 + 4].try_into().unwrap()));
        let time_us = u64::from_le_bytes(bytes[20..].try_into().unwrap());
        Self { process, window, virtual_key, scan, modifiers, time_us }
    }

    pub fn to_bytes(self) -> [u8; SESSION_KEY_BYTES] {
        let mut bytes = [0; SESSION_KEY_BYTES];
        for (field, value) in bytes[..20].chunks_exact_mut(4).zip([
            self.process, self.window, self.virtual_key, self.scan, self.modifiers,
        ]) {
            field.copy_from_slice(&value.to_le_bytes());
        }
        bytes[20..].copy_from_slice(&self.time_us.to_le_bytes());
        bytes
    }
}

pub(crate) fn pm_key_params(key: u32, scan: u32, modifiers: u16, caps: bool, was_down: bool, lone: bool) -> (u32, u32) {
    const KC_CHAR: u16 = 1;
    const KC_VIRTUALKEY: u16 = 2;
    const KC_SCANCODE: u16 = 4;
    const KC_SHIFT: u16 = 8;
    const KC_CTRL: u16 = 16;
    const KC_ALT: u16 = 32;
    const KC_KEYUP: u16 = 64;
    const KC_PREVDOWN: u16 = 128;
    const KC_LONEKEY: u16 = 256;

    let shift = modifiers & KC_SHIFT != 0;
    let virtual_key = match key {
        0x08 => 0x05,
        0x09 if shift => 0x07,
        0x09 => 0x06,
        0x0d => 0x08,
        0x10..=0x12 => key - 7,
        0x13 => 0x0d,
        0x14 => 0x0e,
        0x1b => 0x0f,
        0x20..=0x28 => key - 0x10,
        0x2d..=0x2e => key - 0x13,
        0x70..=0x87 => key - 0x50,
        0x90 => 0x1d,
        0x91 => 0x1c,
        _ => 0,
    };
    let modified = modifiers & (KC_CTRL | KC_ALT) != 0;
    let character = if modified && virtual_key != 0 {
        0
    } else {
        match key {
            0x41..=0x5a if shift ^ caps => key as u8,
            0x41..=0x5a => key as u8 + 32,
            0x30..=0x39 if shift => b")!@#$%^&*("[(key - 0x30) as usize],
            0x30..=0x39 | 0x08 | 0x09 | 0x0d | 0x1b | 0x20 => key as u8,
            0xba..=0xc0 if shift => b":+<_>?~"[(key - 0xba) as usize],
            0xba..=0xc0 => b";=,-./`"[(key - 0xba) as usize],
            0xdb..=0xde if shift => [b'{', b'|', b'}', b'"'][(key - 0xdb) as usize],
            0xdb..=0xde => [b'[', b'\\', b']', 39][(key - 0xdb) as usize],
            _ => 0,
        }
    };
    let flags = modifiers | KC_SCANCODE
        | u16::from(character != 0 && !modified) * KC_CHAR
        | u16::from(virtual_key != 0) * KC_VIRTUALKEY
        | u16::from(scan & 0x80 != 0) * KC_KEYUP
        | u16::from(was_down) * KC_PREVDOWN
        | u16::from(lone) * KC_LONEKEY;
    ((scan & 0x7f) << 24 | 1 << 16 | u32::from(flags), virtual_key << 16 | u32::from(character))
}

pub const USER_INPUT_PATH: &[u8] = b"/dev/userinput";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SessionPointer {
    pub process: u32,
    /// The recipient's capture window when the server returned the record.
    pub capture: u32,
    /// A window that roots local hit testing when capture is clear.
    pub target: u32,
    /// Ask the owner to hit-test the entire local subtree rooted at target.
    pub target_subtree: bool,
    pub x: u16,
    pub y: u16,
    pub action: u8,
    pub buttons: u8,
    pub swapped: bool,
    pub time_us: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SessionInput {
    Key(SessionKey),
    Pointer(SessionPointer),
}

impl SessionInput {
    pub fn from_bytes(bytes: [u8; SESSION_KEY_BYTES]) -> Option<Self> {
        let wire = SessionKey::from_bytes(bytes);
        if wire.virtual_key != 0 {
            return Some(Self::Key(wire));
        }
        let x = wire.scan as u16;
        let y = (wire.scan >> 16) as u16;
        let action = wire.modifiers as u8;
        let buttons = (wire.modifiers >> 8) as u8;
        let targeted = wire.modifiers & (1 << 16) != 0;
        let target_subtree = wire.modifiers & (1 << 18) != 0;
        if x >= 720 || y >= 348 || action > 6 || buttons > 7
            || wire.modifiers >> 19 != 0 || targeted && wire.window == 0
            || target_subtree && !targeted
        {
            return None;
        }
        Some(Self::Pointer(SessionPointer {
            process: wire.process, capture: if targeted { 0 } else { wire.window },
            target: if targeted { wire.window } else { 0 }, target_subtree, x, y, action, buttons, swapped: wire.modifiers & (1 << 17) != 0, time_us: wire.time_us,
        }))
    }

    pub fn process(self) -> u32 {
        match self {
            Self::Key(key) => key.process,
            Self::Pointer(pointer) => pointer.process,
        }
    }

    pub(crate) fn window(self) -> u32 {
        match self {
            Self::Key(key) => key.window,
            Self::Pointer(pointer) => pointer.target,
        }
    }

    pub fn to_bytes(self) -> [u8; SESSION_KEY_BYTES] {
        match self {
            Self::Key(key) => key,
            Self::Pointer(pointer) => SessionKey {
                process: pointer.process, window: if pointer.target == 0 { pointer.capture } else { pointer.target }, virtual_key: 0,
                scan: u32::from(pointer.x) | (u32::from(pointer.y) << 16),
                modifiers: u32::from(pointer.action) | (u32::from(pointer.buttons) << 8) | (u32::from(pointer.target != 0) << 16)
                    | (u32::from(pointer.swapped) << 17)
                    | (u32::from(pointer.target_subtree) << 18),
                time_us: pointer.time_us,
            },
        }.to_bytes()
    }

    fn visible_to(self, process: u32, keys_only: bool) -> bool {
        self.process() == process && (!keys_only || matches!(self, Self::Key(_)))
    }

    fn motion_owner(self) -> Option<u32> {
        match self {
            Self::Pointer(pointer) if pointer.action == 0 => Some(pointer.process),
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
struct QueuedInput {
    input: SessionInput,
    attempts: PointerAttempts,
    offered: bool,
}

impl QueuedInput {
    fn ready_for(self, process: u32, keys_only: bool) -> bool {
        !self.offered && self.input.visible_to(process, keys_only)
    }
}

pub(crate) struct SessionDeviceInput {
    records: [Option<QueuedInput>; CAPACITY],
    len: usize,
    pending_pointer_motion: Option<SessionInput>,
}

impl SessionDeviceInput {
    pub(crate) const fn new() -> Self {
        Self { records: [None; CAPACITY], len: 0, pending_pointer_motion: None }
    }

    pub(crate) fn push(&mut self, input: SessionInput) -> Result<(), u32> {
        self.push_input(input, None::<fn()>)
    }

    pub(crate) fn push_hardware(
        &mut self, input: SessionInput, report_overrun: impl FnMut(),
    ) -> Result<(), u32> {
        self.push_input(input, Some(report_overrun))
    }

    fn push_input(&mut self, input: SessionInput, mut report_overrun: Option<impl FnMut()>) -> Result<(), u32> {
        if self.pending_pointer_motion.is_none() || report_overrun.is_some() {
            if let (SessionInput::Key(key), Some(Some(QueuedInput { input: SessionInput::Key(previous), .. }))) =
                (input, self.records[..self.len].last_mut())
            {
                if previous.append_repeat(key) {
                    return Ok(());
                }
            }
        }
        if let Some(owner) = input.motion_owner() {
            if (self.pending_pointer_motion.is_none() || report_overrun.is_none())
                && self.replace_tail_motion(input, owner)
            {
                return Ok(());
            }
            if self.len == CAPACITY {
                self.pending_pointer_motion = Some(input);
                return Ok(());
            }
        } else if let Some(report) = &mut report_overrun {
            // OEM tries to insert the pending motion before the next physical edge.
            if let Some(motion) = self.pending_pointer_motion.take() {
                if !self.replace_tail_motion(motion, motion.process()) {
                    if self.len == CAPACITY {
                        report();
                    } else {
                        self.append(motion);
                    }
                }
            }
        }
        if self.len == CAPACITY {
            if let Some(report) = &mut report_overrun {
                report();
            }
            return Err(EAGAIN);
        }
        self.append(input);
        Ok(())
    }

    fn replace_tail_motion(&mut self, input: SessionInput, owner: u32) -> bool {
        let Some(last) = self.records[..self.len].last_mut().and_then(Option::as_mut)
            .filter(|record| !record.offered && record.attempts == NO_POINTER_ATTEMPTS
                && record.input.motion_owner() == Some(owner))
        else { return false };
        last.input = input;
        true
    }

    pub(crate) fn pointer_offer(&self, sample: SessionPointer) -> Option<(usize, PointerAttempts)> {
        self.records[..self.len].iter().enumerate().find_map(|(index, entry)| {
            entry.filter(|record| record.offered && record.input == SessionInput::Pointer(sample))
                .map(|record| (index, record.attempts))
        })
    }

    pub(crate) fn resolve_pointer_offer(&mut self, index: usize, target: Option<SessionPointer>) {
        if let Some(pointer) = target {
            let record = self.records[index].as_mut().unwrap();
            record.input = SessionInput::Pointer(pointer);
            record.offered = false;
        } else {
            self.remove(index);
            self.promote_pointer_motion();
        }
    }

    #[cfg(test)]
    pub(crate) fn take(&mut self, process: u32, keys_only: bool) -> Result<SessionInput, u32> {
        self.take_for_delivery(process, keys_only, |_| None)
    }

    pub(crate) fn take_for_delivery(
        &mut self, process: u32, keys_only: bool, pointer_slot: impl FnOnce(&mut SessionPointer) -> Option<usize>,
    ) -> Result<SessionInput, u32> {
        let mut index = self.records[..self.len].iter()
            .position(|entry| entry.is_some_and(|record| record.ready_for(process, keys_only)))
            .ok_or(EAGAIN)?;
        let mut record = self.records[index].unwrap();
        if let SessionInput::Pointer(pointer) = &mut record.input {
            let previous_offer = self.records[..self.len].iter().position(|entry| {
                entry.is_some_and(|entry| entry.offered && entry.input.process() == process)
            });
            if let Some(previous) = previous_offer {
                self.remove(previous);
                index -= usize::from(previous < index);
            }
            if let Some(window) = pointer_slot(pointer) {
                record.attempts[window / 32] |= 1 << (window % 32);
                record.offered = true;
            }
        }
        if record.offered {
            self.records[index] = Some(record);
        } else {
            self.remove(index);
        }
        self.promote_pointer_motion();
        Ok(record.input)
    }

    fn remove(&mut self, index: usize) {
        self.records.copy_within(index + 1..self.len, index);
        self.len -= 1;
        self.records[self.len] = None;
    }

    pub(crate) fn pending_bytes(&self, process: u32, keys_only: bool) -> usize {
        self.records[..self.len].iter().flatten()
            .filter(|record| record.ready_for(process, keys_only)).count() * SESSION_KEY_BYTES
    }

    pub(crate) fn retain(&mut self, keep: impl Fn(SessionInput, bool) -> bool) {
        let mut end = 0;
        for index in 0..self.len {
            if let Some(record) = self.records[index].filter(|record| keep(record.input, record.offered)) {
                self.records[end] = Some(record);
                end += 1;
            }
        }
        self.records[end..self.len].fill(None);
        self.len = end;
        self.pending_pointer_motion = self.pending_pointer_motion.filter(|&input| keep(input, false));
        self.promote_pointer_motion();
    }

    fn promote_pointer_motion(&mut self) {
        if self.len < CAPACITY {
            if let Some(input) = self.pending_pointer_motion.take() {
                self.append(input);
            }
        }
    }

    fn append(&mut self, input: SessionInput) {
        self.records[self.len] = Some(QueuedInput { input, attempts: NO_POINTER_ATTEMPTS, offered: false });
        self.len += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adjacent_keydowns_share_one_wire_record_and_keep_first_timestamp() {
        let mut queue = SessionDeviceInput::new();
        let key = SessionKey {
            process: 1, window: 4, virtual_key: 65, scan: 0x1e, modifiers: 1, time_us: 32,
        };
        for time_us in 32..=72 {
            queue.push(SessionInput::Key(SessionKey { time_us, ..key })).unwrap();
        }
        let release = SessionKey { scan: 0x9e, time_us: 73, ..key };
        let other_window = SessionKey { window: 5, time_us: 75, ..key };
        for sample in [release, release, other_window, key] {
            queue.push(SessionInput::Key(sample)).unwrap();
        }
        assert_eq!(queue.pending_bytes(1, true), 5 * SESSION_KEY_BYTES);
        let first = queue.take(1, true).unwrap();
        let repeat = SessionKey::from_bytes(first.to_bytes());
        assert_eq!((repeat.repeat_count(), repeat.time_us, repeat.modifiers & 1), (41, 32, 1));
        for sample in [release, release, other_window, key] {
            assert_eq!(queue.take(1, true), Ok(SessionInput::Key(sample)));
        }
    }

    #[test]
    fn full_queue_keeps_only_the_latest_deferred_motion() {
        let mut queue = SessionDeviceInput::new();
        let key = |scan| SessionInput::Key(SessionKey {
            process: 1, window: 4, virtual_key: 65, scan, modifiers: 0, time_us: 32,
        });
        let pointer = |x, action| SessionInput::Pointer(SessionPointer {
            process: 2, capture: 0, target: 0, target_subtree: false, x, y: 170, action, buttons: u8::from(action == 1), swapped: false, time_us: u64::from(x),
        });
        for scan in 0..CAPACITY as u32 {
            queue.push(key(scan)).unwrap();
        }
        queue.push(pointer(10, 0)).unwrap();
        queue.push(pointer(20, 0)).unwrap();
        assert_eq!(queue.push(pointer(20, 1)), Err(EAGAIN));
        assert_eq!(queue.take(2, false), Err(EAGAIN));
        assert_eq!(queue.take(1, true), Ok(key(0)));
        assert_eq!(queue.pending_bytes(2, false), SESSION_KEY_BYTES);
        assert_eq!(queue.pending_bytes(2, true), 0);
        assert_eq!(queue.push(key(31)), Err(EAGAIN));
        for scan in 1..CAPACITY as u32 {
            assert_eq!(queue.take(1, true), Ok(key(scan)));
        }
        assert_eq!(queue.take(2, false), Ok(pointer(20, 0)));
        assert_eq!(queue.take(2, false), Err(EAGAIN));

        for scan in 0..CAPACITY as u32 {
            queue.push(key(scan)).unwrap();
        }
        queue.push(pointer(30, 0)).unwrap();
        queue.retain(|input, _| input.process() != 2);
        assert_eq!(queue.take(1, true), Ok(key(0)));
        assert_eq!(queue.take(2, false), Err(EAGAIN));
    }

    #[test]
    fn interleaved_keys_and_pointer_edges_keep_order() {
        let mut queue = SessionDeviceInput::new();
        let pointer = |x, action| SessionInput::Pointer(SessionPointer {
            process: 1, capture: 4, target: 0, target_subtree: false, x, y: 170, action, buttons: u8::from(action == 1), swapped: false, time_us: 32,
        });
        let key = SessionInput::Key(SessionKey {
            process: 1, window: 4, virtual_key: 65, scan: 30, modifiers: 0, time_us: 32,
        });
        for input in [pointer(10, 0), pointer(20, 0), key, pointer(30, 0), pointer(30, 1)] {
            assert_eq!(SessionInput::from_bytes(input.to_bytes()), Some(input));
            queue.push(input).unwrap();
        }
        assert_eq!(queue.pending_bytes(1, true), SESSION_KEY_BYTES);
        assert_eq!(queue.pending_bytes(2, false), 0);
        for expected in [pointer(20, 0), key, pointer(30, 0), pointer(30, 1)] {
            assert_eq!(queue.take(1, false), Ok(expected));
        }
    }
}
