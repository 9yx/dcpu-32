#[path = "../../arch/arm64/tb128fu/process_ram.rs"]
mod process_ram;
#[path = "../../arch/arm64/tb128fu/adreno.rs"]
mod adreno;
#[path = "terminal/touch.rs"]
mod touch;
#[path = "terminal/browser.rs"]
mod browser;
#[path = "../../arch/arm64/tb128fu/controls.rs"]
mod controls;
#[path = "terminal/debug.rs"]
mod debug;
mod display {
    pub const WIDTH: usize = 300;
    pub const HEIGHT: usize = 1;
    pub fn pixels() -> impl Iterator<Item = u32> {
        std::iter::repeat_n(0xff123456, 299).chain([0xff112233])
    }
}
#[path = "../../arch/arm64/tb128fu/dwc3.rs"]
mod dwc3;
