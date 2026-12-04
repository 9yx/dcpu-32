//! Single queue pair Ethernet card with no checksum or segmentation offloads.
use crate::{
    ethernet::{FRAME_MAX, FRAME_MIN},
    virtio::Device,
};
use dcpu32_domain::ports::{BusError, Width};

const HEADER: usize = 12;
const MAC: [u8; 6] = [2, 0, 0, 0, 0, 2];

#[derive(Default)]
pub struct Net {
    incoming: Option<Vec<u8>>,
    outgoing: Option<Vec<u8>>,
}

impl Net {
    pub fn can_receive(&self) -> bool {
        self.incoming.is_none()
    }
    pub fn receive(&mut self, frame: &[u8]) -> bool {
        if !self.can_receive() || !(FRAME_MIN..=FRAME_MAX).contains(&frame.len()) {
            return false;
        }
        self.incoming = Some(frame.to_vec());
        true
    }
    pub fn transmit(&self) -> Option<&[u8]> {
        self.outgoing.as_deref()
    }
    pub fn complete_transmit(&mut self) {
        self.outgoing = None;
    }
}

impl Device for Net {
    const ID: u32 = 1;
    const QUEUES: usize = 2;
    fn features(&self) -> u64 {
        1 << 5
    } // VIRTIO_NET_F_MAC
    fn reset(&mut self) {
        *self = Self::default();
    }
    fn read_config(&self, offset: u32, width: Width) -> Result<u32, BusError> {
        let start = offset as usize;
        let size = width.bytes();
        let data = MAC
            .get(start..start.checked_add(size).ok_or(BusError)?)
            .ok_or(BusError)?;
        let mut word = [0; 4];
        word[..size].copy_from_slice(data);
        Ok(u32::from_le_bytes(word))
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
            0 if request.is_empty() && writable >= HEADER => {
                let Some(frame) = &self.incoming else {
                    return Ok(None);
                };
                if writable < HEADER + frame.len() {
                    return Err(());
                }
                let mut packet = vec![0; HEADER];
                packet.extend_from_slice(frame);
                self.incoming = None;
                Ok(Some(packet))
            }
            1 if writable == 0
                && (HEADER + FRAME_MIN..=HEADER + FRAME_MAX).contains(&request.len()) =>
            {
                if request[0] != 0 || request[1] != 0 {
                    return Err(());
                }
                if self.outgoing.is_some() {
                    return Ok(None);
                }
                self.outgoing = Some(request[HEADER..].to_vec());
                Ok(Some(Vec::new()))
            }
            _ => Err(()),
        }
    }
}

#[cfg(test)]
mod tests;
