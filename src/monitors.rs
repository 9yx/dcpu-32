//! Host event dispatch for the two optional graphics cards.
#[path = "virtio_input.rs"]
mod virtio_input;
use crate::{hgc_monitor, virtio_monitor};
use dcpu32::board::Board;
use sdl3::{
    event::{Event, WindowEvent},
    keyboard::Keycode,
};
use std::io;

pub struct Monitors<'a> {
    events: sdl3::EventPump,
    hgc: Option<hgc_monitor::Monitor>,
    gpu: Option<virtio_monitor::Monitor<'a>>,
}

impl<'a> Monitors<'a> {
    pub fn open(
        hgc: bool,
        gpu: Option<virtio_monitor::Monitor<'a>>,
    ) -> Result<Option<Self>, String> {
        if !hgc && gpu.is_none() {
            return Ok(None);
        }
        let sdl = sdl3::init().map_err(|e| e.to_string())?;
        Ok(Some(Self {
            events: sdl.event_pump().map_err(|e| e.to_string())?,
            hgc: hgc.then(|| hgc_monitor::Monitor::open(&sdl)).transpose()?,
            gpu,
        }))
    }

    pub fn update(&mut self, board: &mut Board) -> io::Result<bool> {
        for _ in 0..256 {
            let Some(event) = self.events.poll_event() else {
                break;
            };
            if closes(&event) {
                return Ok(false);
            }
            self.event(&event, board);
        }
        self.draw(board, false)?;
        Ok(true)
    }

    pub fn show_final(&mut self, board: &mut Board) -> io::Result<()> {
        self.draw(board, true)?;
        loop {
            let event = self.events.wait_event();
            if closes(&event)
                || matches!(
                    event,
                    Event::KeyDown {
                        keycode: Some(Keycode::Escape | Keycode::Return),
                        ..
                    }
                )
            {
                return Ok(());
            }
            if matches!(
                event,
                Event::Window { .. } | Event::RenderDeviceReset { .. }
            ) {
                self.event(&event, board);
                self.draw(board, false)?;
            }
        }
    }

    fn event(&mut self, event: &Event, board: &mut Board) {
        let window_id = event.get_window_id();
        let gpu = self
            .gpu
            .as_ref()
            .map(|m| m.window())
            .filter(|w| Some(w.id()) == window_id);
        let hgc = self
            .hgc
            .as_ref()
            .map(|m| m.window())
            .filter(|w| Some(w.id()) == window_id);
        if let Some(window) = gpu.or(hgc) {
            virtio_input::dispatch(event, board, |x, y| {
                let (pw, ph) = window.size_in_pixels();
                if pw == 0 || ph == 0 {
                    return (0, 0);
                }
                let viewport = if gpu.is_some() {
                    let scale = (pw as f64 / 2560.).min(ph as f64 / 1440.);
                    let (w, h) = ((2560. * scale) as u32, (1440. * scale) as u32);
                    sdl3::rect::Rect::new(((pw - w) / 2) as i32, ((ph - h) / 2) as i32, w, h)
                } else {
                    hgc_monitor::viewport(pw, ph)
                };
                virtio_input::coordinates((x, y), window.size(), (pw, ph), viewport)
            });
        }
        if let Some(hgc) = &mut self.hgc {
            hgc.event(event, board);
        }
        if let Some(gpu) = &mut self.gpu {
            gpu.event(event);
        }
    }

    fn draw(&mut self, board: &mut Board, force: bool) -> io::Result<()> {
        if let Some(hgc) = &mut self.hgc {
            hgc.update(board, &self.events, force)?;
        }
        if let Some(gpu) = &mut self.gpu {
            gpu.update(board.virtio_gpu_mut().expect("installed VirtIO GPU"), force)?;
        }
        Ok(())
    }
}

fn closes(event: &Event) -> bool {
    matches!(
        event,
        Event::Quit { .. }
            | Event::Window {
                win_event: WindowEvent::CloseRequested,
                ..
            }
    )
}

pub fn exposes(event: &Event, id: u32) -> bool {
    matches!(event, Event::Window {
        window_id,
        win_event: WindowEvent::Exposed | WindowEvent::Resized(..) | WindowEvent::PixelSizeChanged(..)
            | WindowEvent::Restored | WindowEvent::Shown | WindowEvent::DisplayChanged(..),
        ..
    } if *window_id == id)
}
