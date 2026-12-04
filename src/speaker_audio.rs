use dcpu32::board::{SpeakerPlayback, SPEAKER_PIT_HZ};
use sdl3::audio::{AudioDevice, AudioFormat, AudioSpec, AudioStreamOwner};

const SAMPLE_RATE: u32 = 48_000;
const MAX_QUEUED_BYTES: i32 = SAMPLE_RATE as i32 / 2;
const AMPLITUDE: i16 = 3072;

pub struct SpeakerAudio {
    stream: AudioStreamOwner,
    _device: AudioDevice,
}

impl SpeakerAudio {
    pub fn open() -> Result<Self, sdl3::Error> {
        let sdl = sdl3::init()?;
        let audio = sdl.audio()?;
        let spec = AudioSpec::new(Some(SAMPLE_RATE as i32), Some(1), Some(AudioFormat::s16_sys()));
        let device = audio.open_playback_device(&spec)?;
        let stream = audio.new_playback_stream(&spec, None)?;
        device.bind_stream(&stream)?;
        stream.resume()?;
        Ok(Self { stream, _device: device })
    }

    pub fn drain(
        &mut self,
        mut next: impl FnMut() -> Option<SpeakerPlayback>,
    ) -> Result<(), sdl3::Error> {
        while self.stream.queued_bytes()? < MAX_QUEUED_BYTES {
            let Some(playback) = next() else { break };
            self.stream.put_data_i16(&samples(playback))?;
        }
        Ok(())
    }
}

fn samples(playback: SpeakerPlayback) -> Vec<i16> {
    let mut output = Vec::new();
    for tone in [Some(playback.first), playback.second].into_iter().flatten() {
        let count = u32::from(tone.duration_ms) * SAMPLE_RATE / 1000;
        let period = u64::from(tone.divisor) * u64::from(SAMPLE_RATE);
        let mut phase = 0;
        for _ in 0..count {
            output.push(if phase * 2 < period { AMPLITUDE } else { -AMPLITUDE });
            phase = (phase + u64::from(SPEAKER_PIT_HZ)) % period;
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    use dcpu32::board::SpeakerTone;

    const BEEP: SpeakerPlayback = SpeakerPlayback {
        first: SpeakerTone { divisor: 0x0533, duration_ms: 33 },
        second: Some(SpeakerTone { divisor: 0x0633, duration_ms: 47 }),
    };

    #[test]
    fn speaker_renders_two_divisors_and_their_exact_sample_counts() {
        let output = samples(BEEP);
        assert_eq!(output.len(), 3_840);
        let (first, second) = output.split_at(1_584);
        let half_period = |tone: &[i16]| tone.iter().position(|&sample| sample < 0);
        assert_eq!(half_period(first), Some(27));
        assert_eq!(half_period(second), Some(32));
    }

    #[test]
    #[ignore = "requires SDL audio or SDL_AUDIODRIVER=dummy"]
    fn speaker_submits_pcm_to_the_sdl_stream() {
        let mut audio = SpeakerAudio::open().unwrap();
        audio.stream.pause().unwrap();
        let mut pending = Some(BEEP);
        audio.drain(|| pending.take()).unwrap();
        assert!(pending.is_none());
        assert_eq!(audio.stream.queued_bytes().unwrap(), 7_680);
    }
}
