//! QEMU input fixture for the button and touch test image.
use core::cell::Cell;
pub fn command(second: u64) -> Option<&'static [u8]> {
    match second {
        2 => Some(b":gpi\n"),
        3 => Some(b":put notes.txt hello\n"),
        4 => Some(b":rm notes.txt\n"),
        5 => Some(b":gpi\n"),
        6 => Some(b":usb\n"),
        7 => Some(b":files\n"),
        8 => Some(b"d\n"),
        9 | 10 => Some(b"p\n"),
        // Move off the second file, tap it at (200,1450), then Back (800,1690).
        11 => Some(b"u\n"),
        12 => Some(b"t#(6J\n"),
        13 => Some(b"t,@::\n"),
        _ => None,
    }
}
pub struct Pmic(Cell<usize>);
impl Pmic {
    const BUTTONS: [u8; 14] = [0, 2, 0, 4, 0, 1, 0, 4, 0, 1, 0, 4, 0, 1];

    pub fn buttons_done(&self) -> bool {
        self.0.get() / 5 >= Self::BUTTONS.len()
    }

    pub fn probe(_: u64) -> Option<Self> {
        Some(Self(Cell::new(0)))
    }
    pub fn keys(&self) -> Option<u8> {
        let step = self.0.get();
        self.0.set(step.saturating_add(1));
        Some(*Self::BUTTONS.get(step / 5).unwrap_or(&0))
    }
    pub fn rtc(&self) -> Option<u32> {
        Some(45296)
    }
}
