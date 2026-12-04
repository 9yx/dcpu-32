use dcpu32::board::Board;
use sdl3::audio::{AudioDevice, AudioFormat, AudioSpec, AudioStreamOwner};

pub struct PcmAudio {
    stream: AudioStreamOwner,
    _device: AudioDevice,
}
impl PcmAudio {
    pub fn open() -> Result<Self, sdl3::Error> {
        let audio = sdl3::init()?.audio()?;
        let spec = AudioSpec::new(Some(48_000), Some(2), Some(AudioFormat::s16_sys()));
        let device = audio.open_playback_device(&spec)?;
        let stream = audio.new_playback_stream(&spec, None)?;
        device.bind_stream(&stream)?;
        stream.resume()?;
        Ok(Self {
            stream,
            _device: device,
        })
    }
    pub fn drain(&mut self, board: &mut Board) -> Result<(), sdl3::Error> {
        // Keep at most about 100 ms in the SDL stream before pulling another period.
        while self.stream.queued_bytes()? < 19_200 {
            let Some(samples) = board.take_virtio_pcm() else {
                break;
            };
            self.stream.put_data_i16(&samples)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{monitors::Monitors, virtio_monitor};
    use dcpu32::{board::FileDisk, runtime::Machine};
    use sdl3::{
        event::Event,
        keyboard::{Mod, Scancode},
        mouse::MouseState,
    };

    #[test]
    #[ignore = "built by make -C os virtio-media-sdl-check"]
    fn sdl_window_input_and_audio_stream_with_real_guest() {
        let image = std::fs::read(std::env::var_os("DCPU32_MEDIA_IMAGE").unwrap()).unwrap();
        let archive = std::env::var_os("DCPU32_MEDIA_ARCHIVE").unwrap();
        let mut board = Board::new(64 << 20, &image).unwrap();
        board.attach_virtio_input();
        board.attach_virtio_sound();
        board.attach_virtio_gpu();
        board
            .attach_disk(Box::new(FileDisk::open(archive, true).unwrap()))
            .unwrap();
        let mut m = Machine::new(board, true);
        let sdl = sdl3::init().unwrap();
        let events = sdl.event().unwrap();
        let canvas = virtio_monitor::open_canvas().unwrap();
        let id = canvas.window().id();
        let (w, h) = canvas.window().size();
        let textures = canvas.texture_creator();
        let gpu = virtio_monitor::Monitor::new((canvas, &textures));
        let mut monitors = Monitors::open(false, Some(gpu)).unwrap().unwrap();
        let mut audio = PcmAudio::open().unwrap();
        audio.stream.pause().unwrap();
        let mut console = Vec::new();
        let mut sent = false;
        for _ in 0..16000 {
            let (steps, _) = m.run(8192);
            console.extend(m.bus.take_output());
            if !sent && console.ends_with(b"virtio-media ready\n") {
                events
                    .push_event(Event::MouseMotion {
                        timestamp: 0,
                        window_id: id,
                        which: 0,
                        mousestate: MouseState::from_sdl_state(0),
                        x: w as f32 / 2.,
                        y: h as f32 / 2.,
                        xrel: 1.,
                        yrel: 1.,
                    })
                    .unwrap();
                events
                    .push_event(Event::KeyDown {
                        timestamp: 0,
                        window_id: id,
                        keycode: Some(sdl3::keyboard::Keycode::A),
                        scancode: Some(Scancode::A),
                        keymod: Mod::NOMOD,
                        repeat: false,
                        which: 0,
                        raw: 0,
                    })
                    .unwrap();
                assert!(monitors.update(&mut m.bus).unwrap());
                sent = true;
            }
            if sent {
                audio.drain(&mut m.bus).unwrap();
            }
            if console.ends_with(b"virtio-media ok\n") {
                assert_eq!(audio.stream.queued_bytes().unwrap(), 12 + 5 * 4096);
                return;
            }
            if steps < 8192 {
                break;
            }
        }
        panic!(
            "PC {:#x} UART {:?}",
            m.cpu.state.pc,
            String::from_utf8_lossy(&console)
        );
    }
}
