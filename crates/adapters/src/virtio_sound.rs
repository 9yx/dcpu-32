//! Single-stream VirtIO sound playback, stereo S16LE at 48 kHz.
use crate::virtio::Device;
use dcpu32_domain::ports::{BusError, Width};
use std::collections::VecDeque;

const OK: u32 = 0x8000;
const BAD: u32 = 0x8001;
const IO_ERR: u32 = 0x8003;
const UNSUPPORTED: u32 = 0x8002;
#[derive(Default, PartialEq, Eq)]
enum State {
    #[default]
    Idle,
    Configured,
    Prepared,
    Playing,
    Stopped,
}
#[derive(Default)]
pub struct Sound {
    state: State,
    limit: usize,
    queued: usize,
    releasing: bool,
    pcm: VecDeque<Vec<i16>>,
}
fn word(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(offset..offset + 4)?.try_into().ok()?,
    ))
}
impl Sound {
    pub(crate) fn releasing(&self) -> bool {
        self.releasing
    }

    pub fn take_pcm(&mut self) -> Option<Vec<i16>> {
        if self.state != State::Playing {
            return None;
        }
        let block = self.pcm.pop_front()?;
        self.queued -= block.len() * 2;
        Some(block)
    }
    fn clear(&mut self) {
        self.pcm.clear();
        self.queued = 0;
    }
    fn control(&mut self, req: &[u8], writable: usize) -> Result<Vec<u8>, ()> {
        if writable < 4 {
            return Err(());
        }
        let status = match word(req, 0) {
            Some(0x100)
                if word(req, 4) == Some(0)
                    && word(req, 8) == Some(1)
                    && word(req, 12) == Some(32) =>
            {
                if writable < 36 {
                    return Err(());
                }
                let mut info = vec![0; 36];
                info[..4].copy_from_slice(&OK.to_le_bytes());
                info[12] = 1 << 5;
                info[20] = 1 << 7;
                info[29] = 2;
                info[30] = 2;
                return Ok(info);
            }
            Some(0x101)
                if req.len() == 24
                    && word(req, 4) == Some(0)
                    && matches!(
                        self.state,
                        State::Idle | State::Configured | State::Prepared
                    ) =>
            {
                let buffer = word(req, 8).unwrap() as usize;
                let period = word(req, 12).unwrap() as usize;
                if req[20..23] != [2, 5, 7] || word(req, 16) != Some(0) {
                    UNSUPPORTED
                } else if !(4..=1024 * 1024).contains(&buffer)
                    || period == 0
                    || period > buffer
                    || period % 4 != 0
                    || buffer % period != 0
                {
                    BAD
                } else {
                    self.clear();
                    self.limit = buffer;
                    self.state = State::Configured;
                    OK
                }
            }
            Some(0x102..=0x105) if req.len() == 8 && word(req, 4) == Some(0) => {
                match (word(req, 0).unwrap(), &self.state) {
                    (0x102, State::Configured | State::Prepared) => {
                        self.clear();
                        self.state = State::Prepared;
                        OK
                    }
                    (0x103, State::Prepared | State::Stopped) => {
                        self.clear();
                        self.state = State::Configured;
                        OK
                    }
                    (0x104, State::Prepared | State::Stopped) => {
                        self.state = State::Playing;
                        OK
                    }
                    (0x105, State::Playing) => {
                        self.state = State::Stopped;
                        OK
                    }
                    _ => BAD,
                }
            }
            Some(0x100..=0x105) => BAD,
            _ => UNSUPPORTED,
        };
        Ok(status.to_le_bytes().to_vec())
    }
    fn transmit(&mut self, req: &[u8], writable: usize) -> Result<Option<Vec<u8>>, ()> {
        if writable < 8 {
            return Err(());
        }
        let size = req.len().saturating_sub(4);
        let status = if self.releasing
            || !matches!(self.state, State::Prepared | State::Playing)
            || word(req, 0) != Some(0)
            || size == 0
            || size % 4 != 0
            || size > self.limit
        {
            IO_ERR
        } else {
            if size > self.limit - self.queued {
                return Ok(None);
            }
            self.pcm.push_back(
                req[4..]
                    .chunks_exact(2)
                    .map(|p| i16::from_le_bytes([p[0], p[1]]))
                    .collect(),
            );
            self.queued += size;
            OK
        };
        let mut result = status.to_le_bytes().to_vec();
        result.extend((self.queued as u32).to_le_bytes());
        Ok(Some(result))
    }
}
impl Device for Sound {
    const ID: u32 = 25;
    const QUEUES: usize = 4;
    fn reset(&mut self) {
        *self = Self::default();
    }
    fn read_config(&self, offset: u32, width: Width) -> Result<u32, BusError> {
        let mut cfg = [0u8; 12];
        cfg[4] = 1;
        let mut bytes = [0; 4];
        let i = offset as usize;
        bytes[..width.bytes()].copy_from_slice(cfg.get(i..i + width.bytes()).ok_or(BusError)?);
        Ok(u32::from_le_bytes(bytes))
    }
    fn command(
        &mut self,
        queue: usize,
        req: &[u8],
        writable: usize,
        _: &[u8],
        _: usize,
        _: u64,
    ) -> Result<Option<Vec<u8>>, ()> {
        match queue {
            0 if self.releasing => {
                self.releasing = false;
                self.control(req, writable).map(Some)
            }
            0 if writable >= 4
                && req.len() == 8
                && word(req, 0) == Some(0x103)
                && word(req, 4) == Some(0)
                && matches!(self.state, State::Prepared | State::Stopped) =>
            {
                // The board services TX before retrying this control descriptor.
                self.releasing = true;
                Ok(None)
            }
            0 => self.control(req, writable).map(Some),
            1 if req.is_empty() && writable >= 8 => Ok(None),
            2 => self.transmit(req, writable),
            3 if writable >= 8 => {
                let mut status = IO_ERR.to_le_bytes().to_vec();
                status.extend([0; 4]);
                Ok(Some(status))
            }
            _ => Err(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn words(w: &[u32]) -> Vec<u8> {
        w.iter().flat_map(|x| x.to_le_bytes()).collect()
    }
    #[test]
    fn playback_is_ordered_and_bounded_until_host_drains() {
        let mut s = Sound::default();
        let params = words(&[0x101, 0, 8, 4, 0, 0x070502]);
        assert_eq!(s.control(&params, 4).unwrap(), OK.to_le_bytes());
        assert_eq!(s.control(&words(&[0x102, 0]), 4).unwrap(), OK.to_le_bytes());
        let block = words(&[0, 0xfffe0001, 0x1234ffff]);
        assert!(s.transmit(&block, 7).is_err());
        assert!(s.transmit(&block, 8).unwrap().is_some());
        assert!(s.take_pcm().is_none());
        assert_eq!(s.control(&words(&[0x104, 0]), 4).unwrap(), OK.to_le_bytes());
        assert!(s.transmit(&block, 8).unwrap().is_none());
        assert_eq!(s.take_pcm(), Some(vec![1, -2, -1, 0x1234]));
        assert!(s.transmit(&block, 8).unwrap().is_some());
        assert_eq!(s.control(&words(&[0x105, 0]), 4).unwrap(), OK.to_le_bytes());
        let release = words(&[0x103, 0]);
        assert_eq!(s.command(0, &release, 4, &[], 0, 0), Ok(None));
        assert!(s.releasing());
        assert_eq!(
            word(&s.transmit(&block, 8).unwrap().unwrap(), 0),
            Some(IO_ERR)
        );
        assert_eq!(
            s.command(0, &release, 4, &[], 0, 0),
            Ok(Some(OK.to_le_bytes().to_vec()))
        );
        assert!(!s.releasing());
        s.reset();
        assert!(s.take_pcm().is_none());
    }
}
