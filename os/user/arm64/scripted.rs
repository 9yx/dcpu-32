//! QEMU fixture replacing only the PMIC for the button test image.
use core::cell::Cell;
pub struct Pmic(Cell<usize>);
impl Pmic {
    pub fn probe(_: u64) -> Option<Self> {
        Some(Self(Cell::new(0)))
    }
    pub fn keys(&self) -> Option<u8> {
        let step = self.0.get();
        self.0.set(step.saturating_add(1));
        Some(
            *[0, 2, 0, 4, 0, 1, 0, 4, 0, 1, 0, 4, 0, 1]
                .get(step / 5)
                .unwrap_or(&0),
        )
    }
    pub fn rtc(&self) -> Option<u32> {
        Some(45296)
    }
}
