const STROBE: u8 = 1;
const INIT_RELEASED: u8 = 4;
const SELECT: u8 = 8;
const ACK_US: u64 = 5;

pub(crate) struct Printer {
    pub data: u8,
    pub control: u8,
    pub irq: bool,
    pub output: Vec<u8>,
    remaining: u64,
}

impl Default for Printer {
    fn default() -> Self {
        Self {
            data: 0,
            control: SELECT,
            irq: false,
            output: Vec::new(),
            remaining: 0,
        }
    }
}

impl Printer {
    pub fn status(&self) -> u8 {
        let selected = self.control & SELECT != 0;
        let busy = self.remaining > ACK_US;
        let ack = self.remaining != 0 && !busy;
        0x08 | (u8::from(selected) << 4)
            | (u8::from(!ack) << 6)
            | (u8::from(selected && !busy) << 7)
    }

    pub fn write_control(&mut self, value: u8) {
        let old = self.control;
        self.control = value & 0x1f;
        if value & INIT_RELEASED == 0 {
            self.remaining = 0;
            self.irq = false;
        } else if value & SELECT != 0
            && old & STROBE == 0
            && value & STROBE != 0
            && self.remaining == 0
        {
            // The PC latch inverts the physical active-low STROBE signal.
            self.output.push(self.data);
            self.remaining = ACK_US * 2;
        }
    }

    pub fn tick(&mut self, microseconds: u64) {
        if self.remaining != 0 && microseconds >= self.remaining && self.control & 0x10 != 0 {
            self.irq = true;
        }
        self.remaining = self.remaining.saturating_sub(microseconds);
    }
}
