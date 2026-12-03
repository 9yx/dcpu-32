//! PIO state for one Ethernet receive slot and one transmit slot.

use dcpu32_domain::ports::BusError;

pub const FRAME_MIN: usize = 14;
pub const FRAME_MAX: usize = 1514;
const BUFFER_BYTES: usize = 0x600;
const RX_PENDING: u32 = 1;
const TX_DONE: u32 = 2;

pub(crate) struct Ethernet {
    rx: [u8; BUFFER_BYTES],
    tx: [u8; BUFFER_BYTES],
    rx_len: usize,
    tx_len: usize,
    tx_done: bool,
    irq_enable: u32,
}

impl Default for Ethernet {
    fn default() -> Self {
        Self {
            rx: [0; BUFFER_BYTES],
            tx: [0; BUFFER_BYTES],
            rx_len: 0,
            tx_len: 0,
            tx_done: false,
            irq_enable: 0,
        }
    }
}

impl Ethernet {
    pub fn can_receive(&self) -> bool {
        self.rx_len == 0
    }

    pub fn receive(&mut self, frame: &[u8]) -> bool {
        let length = frame.len();
        if !self.can_receive() || !(FRAME_MIN..=FRAME_MAX).contains(&length) {
            return false;
        }
        self.rx[..length].copy_from_slice(frame);
        self.rx[length..length.next_multiple_of(4)].fill(0);
        self.rx_len = length;
        true
    }

    pub fn transmit(&self) -> Option<&[u8]> {
        (self.tx_len != 0).then_some(&self.tx[..self.tx_len])
    }

    pub fn complete_transmit(&mut self) {
        if self.tx_len != 0 {
            self.tx_len = 0;
            self.tx_done = true;
        }
    }

    fn status(&self) -> u32 {
        u32::from(self.rx_len != 0) * RX_PENDING | u32::from(self.tx_done) * TX_DONE
    }

    pub fn irq(&self) -> bool {
        self.status() & self.irq_enable != 0
    }

    pub fn acknowledge(&mut self) {
        self.tx_done = false;
    }

    pub fn read(&self, offset: u32) -> Result<u32, BusError> {
        Ok(match offset {
            0 => 1,
            4 => self.rx_len as u32,
            12 => self.tx_len as u32,
            20 => self.irq_enable,
            24 => self.status(),
            0x100..=0x6fc => {
                let at = (offset - 0x100) as usize;
                let bytes = self.rx[..self.rx_len.next_multiple_of(4)]
                    .get(at..at + 4)
                    .ok_or(BusError)?;
                u32::from_le_bytes(bytes.try_into().unwrap())
            }
            _ => return Err(BusError),
        })
    }

    pub fn write(&mut self, offset: u32, value: u32) -> Result<(), BusError> {
        match offset {
            8 if value == 1 => self.rx_len = 0,
            16 if self.tx_len == 0 && (FRAME_MIN..=FRAME_MAX).contains(&(value as usize)) => {
                self.tx_len = value as usize;
                self.tx_done = false;
            }
            20 if value & !(RX_PENDING | TX_DONE) == 0 => self.irq_enable = value,
            24 if value == TX_DONE => self.acknowledge(),
            24 if value == 0 => (),
            0x800..=0xdfc if self.tx_len == 0 => {
                let at = (offset - 0x800) as usize;
                self.tx[at..at + 4].copy_from_slice(&value.to_le_bytes());
            }
            _ => return Err(BusError),
        }
        Ok(())
    }
}
