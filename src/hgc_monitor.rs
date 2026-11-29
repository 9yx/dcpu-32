//! SDL3 presentation of the monochrome video signal from the Hercules card.
use dcpu32::hgc::{Hgc, Intensity};
use sdl3::event::{Event, WindowEvent};
use sdl3::keyboard::Keycode;
use sdl3::pixels::{Color, PixelFormat};
use sdl3::rect::Rect;
use sdl3::surface::Surface;
use sdl3::sys::surface::SDL_SCALEMODE_NEAREST;
use std::io;
use std::time::{Duration, Instant};

const REFRESH: Duration = Duration::from_millis(20);
const OFF: [u8; 3] = [12, 7, 2];
const AMBER: [u8; 3] = [232, 145, 37];
const BRIGHT_AMBER: [u8; 3] = [255, 194, 86];

pub struct Monitor {
    window: sdl3::video::Window,
    events: sdl3::EventPump,
    surface: Option<Surface<'static>>,
    next_refresh: Instant,
}

impl Monitor {
    pub fn open() -> Result<Self, String> {
        let sdl = sdl3::init().map_err(|e| e.to_string())?;
        let video = sdl.video().map_err(|e| e.to_string())?;
        let window = video
            .window("DCPU-32 · Hercules", 960, 720)
            .position_centered()
            .resizable()
            .high_pixel_density()
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Self {
            window,
            events: sdl.event_pump().map_err(|e| e.to_string())?,
            surface: None,
            next_refresh: Instant::now(),
        })
    }

    pub fn update(&mut self, card: &Hgc) -> io::Result<bool> {
        let mut redraw = Instant::now() >= self.next_refresh;
        for event in self.events.poll_iter().take(256) {
            if closes(&event) {
                return Ok(false);
            }
            redraw |= exposes(&event);
        }
        if redraw {
            self.present(card)?;
            self.next_refresh = Instant::now() + REFRESH;
        }
        Ok(true)
    }

    pub fn show_final(&mut self, card: &Hgc) -> io::Result<()> {
        self.present(card)?;
        loop {
            let event = self.events.wait_event();
            if closes(&event) {
                return Ok(());
            }
            if exposes(&event) {
                self.present(card)?;
            }
        }
    }

    fn present(&mut self, card: &Hgc) -> io::Result<()> {
        let frame = card.frame();
        let mut target = self
            .window
            .surface(&self.events)
            .map_err(io::Error::other)?;
        let (w, h) = (target.width(), target.height());
        if w == 0 || h == 0 {
            return Ok(());
        }
        let viewport_w = w.min(h * 4 / 3).max(1);
        let viewport_h = h.min(w * 3 / 4).max(1);
        let viewport = Rect::new(
            ((w - viewport_w) / 2) as i32,
            ((h - viewport_h) / 2) as i32,
            viewport_w,
            viewport_h,
        );
        target
            .fill_rect(None, Color::BLACK)
            .map_err(io::Error::other)?;
        if frame.width == 0 || frame.height == 0 {
            target
                .fill_rect(viewport, Color::RGB(OFF[0], OFF[1], OFF[2]))
                .map_err(io::Error::other)?;
        } else {
            let (width, height) = (frame.width as u32, frame.height as u32);
            if self
                .surface
                .as_ref()
                .is_none_or(|s| s.width() != width || s.height() != height)
            {
                self.surface = Some(
                    Surface::new(width, height, PixelFormat::RGB24).map_err(io::Error::other)?,
                );
            }
            let surface = self.surface.as_mut().unwrap();
            let pitch = surface.pitch() as usize;
            surface.with_lock_mut(|rgb| {
                for (row, pixels) in rgb
                    .chunks_exact_mut(pitch)
                    .zip(frame.pixels.chunks_exact(frame.width))
                {
                    for (target, shade) in row.chunks_exact_mut(3).zip(pixels) {
                        target.copy_from_slice(&match shade {
                            Intensity::Off => OFF,
                            Intensity::Normal => AMBER,
                            Intensity::Bright => BRIGHT_AMBER,
                        });
                    }
                }
            });
            surface
                .blit_scaled(None, &mut target, viewport, SDL_SCALEMODE_NEAREST)
                .map_err(io::Error::other)?;
        }
        target.update_window().map_err(io::Error::other)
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
            | Event::KeyDown {
                keycode: Some(Keycode::Escape | Keycode::Return),
                ..
            }
    )
}

fn exposes(event: &Event) -> bool {
    matches!(
        event,
        Event::Window {
            win_event: WindowEvent::Exposed
                | WindowEvent::Resized(..)
                | WindowEvent::PixelSizeChanged(..)
                | WindowEvent::Restored
                | WindowEvent::Shown
                | WindowEvent::DisplayChanged(..),
            ..
        }
    )
}
