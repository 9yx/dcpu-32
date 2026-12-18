#[path = "../../arch/arm64/entry_policy.rs"]
mod entry_policy;
#[path = "../../arch/arm64/process_ram.rs"]
mod process_ram;
#[path = "../../arch/arm64/adreno.rs"]
mod adreno;
#[path = "../../arch/arm64/gpucc.rs"]
mod gpucc;
#[path = "../../arch/arm64/pm4.rs"]
mod pm4;
#[path = "../../arch/arm64/gpu_memory.rs"]
mod gpu_memory;
#[path = "../../arch/arm64/adreno_cp.rs"]
mod adreno_cp;
#[path = "../../arch/arm64/rpm.rs"]
mod rpm;
mod touch;
mod browser;
#[path = "../../arch/arm64/controls.rs"]
mod controls;
mod debug;
mod display {
    pub const WIDTH: usize = 300;
    pub const HEIGHT: usize = 1;
    pub fn pixels() -> impl Iterator<Item = u32> {
        std::iter::repeat_n(0xff123456, 299).chain([0xff112233])
    }
}
#[path = "../../arch/arm64/dwc3.rs"]
mod dwc3;
