//! VirtIO input device for an evdev keyboard, absolute and relative pointer.
use crate::virtio::Device;
use dcpu32_domain::ports::{BusError, Width};
use std::collections::VecDeque;

type Event = (u16, u16, i32);
const CAPACITY: usize = 1024;

#[derive(Default)]
pub struct Input {
    select: u8,
    subselect: u8,
    pending: VecDeque<Event>,
}

impl Input {
    /// Queue a complete report, including its terminating SYN_REPORT.
    pub fn push(&mut self, events: &[Event]) {
        if events.is_empty() || events.len() >= CAPACITY {
            return;
        }
        if events.len() + 1 > CAPACITY - self.pending.len() {
            self.pending.clear();
            self.pending.push_back((0, 3, 0)); // SYN_DROPPED
            self.pending.push_back((0, 0, 0));
            if events.len() + 3 > CAPACITY {
                return;
            }
        }
        self.pending.extend(events);
        self.pending.push_back((0, 0, 0));
    }

    fn config(&self) -> [u8; 136] {
        let mut cfg = [0; 136];
        cfg[0] = self.select;
        cfg[1] = self.subselect;
        let data = &mut cfg[8..];
        let size = match (self.select, self.subselect) {
            (1, 0) => {
                let name = b"DCPU-32 keyboard and pointer";
                data[..name.len()].copy_from_slice(name);
                name.len()
            }
            (3, 0) => {
                data[..2].copy_from_slice(&6u16.to_le_bytes());
                8
            }
            (0x11, 0) => {
                data[0] = 9;
                1
            } // SYN_REPORT, SYN_DROPPED
            (0x11, 1) => {
                // Standard PC keys, extended keys and five mouse buttons.
                for code in (1..=83)
                    .chain(87..=88)
                    .chain(96..=100)
                    .chain(102..=111)
                    .chain(125..=126)
                    .chain(272..=276)
                {
                    data[code / 8] |= 1 << (code % 8);
                }
                35
            }
            (0x11, 3) => {
                data[0] = 3;
                1
            } // ABS_X, ABS_Y
            (0x12, axis @ 0..=1) => {
                let max: u32 = if axis == 0 { 2559 } else { 1439 };
                data[4..8].copy_from_slice(&max.to_le_bytes());
                20
            }
            (0x11, 2) => {
                data[0] = 0x43;
                data[1] = 1;
                2
            } // X, Y, HWHEEL, WHEEL
            _ => 0,
        };
        cfg[2] = size as u8;
        cfg
    }
}

impl Device for Input {
    const ID: u32 = 18;
    const QUEUES: usize = 2;
    fn reset(&mut self) {
        *self = Self::default();
    }
    fn read_config(&self, offset: u32, width: Width) -> Result<u32, BusError> {
        let cfg = self.config();
        let mut bytes = [0; 4];
        let offset = offset as usize;
        bytes[..width.bytes()]
            .copy_from_slice(cfg.get(offset..offset + width.bytes()).ok_or(BusError)?);
        Ok(u32::from_le_bytes(bytes))
    }
    fn write_config(&mut self, offset: u32, width: Width, value: u32) -> Result<(), BusError> {
        match (offset, width) {
            (0, Width::Byte) => self.select = value as u8,
            (1, Width::Byte) => self.subselect = value as u8,
            (0, Width::Half | Width::Word) => {
                self.select = value as u8;
                self.subselect = (value >> 8) as u8;
            }
            _ => return Err(BusError),
        }
        Ok(())
    }
    fn command(
        &mut self,
        queue: usize,
        request: &[u8],
        writable: usize,
        _: &[u8],
        _: usize,
        _: u64,
    ) -> Result<Option<Vec<u8>>, ()> {
        match queue {
            0 if request.is_empty() && writable >= 8 => {
                Ok(self.pending.pop_front().map(|(kind, code, value)| {
                    let mut bytes = Vec::with_capacity(8);
                    bytes.extend(kind.to_le_bytes());
                    bytes.extend(code.to_le_bytes());
                    bytes.extend(value.to_le_bytes());
                    bytes
                }))
            }
            1 if request.len() >= 8 && writable == 0 => Ok(Some(Vec::new())),
            _ => Err(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn report_waits_for_a_buffer_and_ends_with_syn() {
        let mut d = Input::default();
        assert_eq!(d.command(0, &[], 8, &[], 0, 0), Ok(None));
        d.push(&[(2, 0, -13)]);
        assert!(d.command(0, &[], 7, &[], 0, 0).is_err());
        assert_eq!(
            d.command(0, &[], 8, &[], 0, 0),
            Ok(Some(vec![2, 0, 0, 0, 243, 255, 255, 255]))
        );
        assert_eq!(d.command(0, &[], 8, &[], 0, 0), Ok(Some(vec![0; 8])));
        d.write_config(0, Width::Half, 0x211).unwrap();
        assert_eq!(d.read_config(8, Width::Half).unwrap(), 0x143);
        for (axis, limit) in [(0u32, 2559u32), (1, 1439)] {
            d.write_config(0, Width::Byte, 0x12).unwrap();
            d.write_config(1, Width::Byte, axis).unwrap();
            assert_eq!(d.read_config(2, Width::Byte).unwrap(), 20);
            assert_eq!(d.read_config(12, Width::Word).unwrap(), limit);
        }

    }
}
