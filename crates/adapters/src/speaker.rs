use dcpu32_domain::ports::BusError;
use std::collections::VecDeque;

const QUEUE_LIMIT: usize = 16;
pub const SPEAKER_PIT_HZ: u32 = 1_193_182;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SpeakerTone {
    pub divisor: u16,
    pub duration_ms: u8,
}

impl SpeakerTone {
    fn decode(word: u32) -> Result<Self, BusError> {
        let divisor = word as u16;
        let duration_ms = u8::try_from(word >> 16).map_err(|_| BusError)?;
        if divisor == 0 || duration_ms == 0 {
            return Err(BusError);
        }
        Ok(Self { divisor, duration_ms })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SpeakerPlayback {
    pub first: SpeakerTone,
    pub second: Option<SpeakerTone>,
}

#[derive(Default)]
pub(crate) struct Speaker {
    staged: Option<SpeakerTone>,
    playback: VecDeque<SpeakerPlayback>,
}

impl Speaker {
    pub(crate) fn read(&self, offset: u32) -> Result<u32, BusError> {
        if offset != 0 {
            return Err(BusError);
        }
        Ok(u32::from(self.playback.len() < QUEUE_LIMIT))
    }

    pub(crate) fn write(&mut self, offset: u32, word: u32) -> Result<(), BusError> {
        match offset {
            0 => self.staged = Some(SpeakerTone::decode(word)?),
            4 if self.playback.len() < QUEUE_LIMIT => {
                let second = (word != 0).then(|| SpeakerTone::decode(word)).transpose()?;
                let first = self.staged.take().ok_or(BusError)?;
                self.playback.push_back(SpeakerPlayback { first, second });
            }
            _ => return Err(BusError),
        }
        Ok(())
    }

    pub(crate) fn take_playback(&mut self) -> Option<SpeakerPlayback> {
        self.playback.pop_front()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::{Board, SPEAKER};
    use dcpu32_domain::ports::{Bus, Mode, Width};

    #[test]
    fn speaker_mmio_commits_tones_atomically_and_bounds_the_queue() {
        let mut board = Board::new(16 << 20, &[]).unwrap();
        let mode = Mode::User;
        let write = |board: &mut Board, offset, word| board.write(SPEAKER + offset, Width::Word, word, mode);
        assert_eq!(board.write(SPEAKER, Width::Byte, 1, mode), Err(BusError));
        assert_eq!(write(&mut board, 4, 0), Err(BusError));

        assert_eq!(write(&mut board, 0, (33 << 16) | 0x0533), Ok(()));
        assert_eq!(write(&mut board, 4, 47 << 16), Err(BusError));
        assert_eq!(board.take_speaker_playback(), None);
        assert_eq!(write(&mut board, 4, (47 << 16) | 0x0633), Ok(()));
        assert_eq!(
            board.take_speaker_playback(),
            Some(SpeakerPlayback {
                first: SpeakerTone { divisor: 0x0533, duration_ms: 33 },
                second: Some(SpeakerTone { divisor: 0x0633, duration_ms: 47 }),
            }),
        );

        for _ in 0..QUEUE_LIMIT {
            assert_eq!(write(&mut board, 0, (1 << 16) | 1), Ok(()));
            assert_eq!(write(&mut board, 4, 0), Ok(()));
        }
        assert_eq!(board.read(SPEAKER, Width::Word, mode), Ok(0));
        assert_eq!(write(&mut board, 4, 0), Err(BusError));
        assert_eq!(board.take_speaker_playback().unwrap().second, None);
        assert_eq!(board.read(SPEAKER, Width::Word, mode), Ok(1));
    }
}
