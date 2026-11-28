//! Outbound port. Address validation must precede any operation with side effects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    User,
    #[default]
    Kernel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Width {
    Byte,
    Half,
    Word,
}
impl Width {
    pub const fn bytes(self) -> usize {
        match self {
            Self::Byte => 1,
            Self::Half => 2,
            Self::Word => 4,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BusError;

pub trait Bus {
    /// Contiguous physical RAM occupies [0, ram_size).
    fn ram_size(&self) -> usize;
    /// Aligned RAM-only fetch, also used for page-table walks. Never reads a device.
    fn ram_word(&self, addr: u32) -> Option<u32>;
    /// A rejected transaction may not have any architectural or device effects.
    fn read(&mut self, pa: u32, width: Width, mode: Mode) -> Result<u32, BusError>;
    fn write(&mut self, pa: u32, width: Width, value: u32, mode: Mode) -> Result<(), BusError>;
    fn pending(&self) -> u32;
}
