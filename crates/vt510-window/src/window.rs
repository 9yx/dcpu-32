use crate::{keyboard, render};
use dcpu32_vt510::{Key, Terminal};
use sdl3::event::{Event, WindowEvent};
use sdl3::pixels::PixelFormat;
use sdl3::surface::Surface;
use std::time::{Duration, Instant};

type Result<T> = std::result::Result<T, String>;

pub struct Window {
    window: sdl3::video::Window,
    events: sdl3::EventPump,
    rgb: Option<Surface<'static>>,
    snapshot: render::Snapshot,
    dirty: bool,
    open: bool,
    suppress_text: bool,
    opened: Instant,
    bell_count: u64,
    bell_until: Option<Instant>,
}

impl Window {
    pub fn open() -> Result<Self> {
        let sdl = sdl3::init().map_err(|e| e.to_string())?;
        let video = sdl.video().map_err(|e| e.to_string())?;
        let mut window = video
            .window("DCPU-32 VT510", 832, 512)
            .position_centered()
            .resizable()
            .build()
            .map_err(|e| e.to_string())?;
        window
            .set_minimum_size(320, 180)
            .map_err(|e| e.to_string())?;
        video.text_input().start(&window);
        let events = sdl.event_pump().map_err(|e| e.to_string())?;
        Ok(Self {
            window,
            events,
            rgb: None,
            snapshot: Default::default(),
            dirty: true,
            open: true,
            suppress_text: false,
            opened: Instant::now(),
            bell_count: 0,
            bell_until: None,
        })
    }

    /// Drain the currently available SDL events without blocking guest execution.
    pub fn poll(&mut self, terminal: &Terminal) -> Result<(bool, Vec<u8>)> {
        let mut bytes = Vec::new();
        let id = self.window.id();
        for ev in self.events.poll_iter().take(256) {
            match ev {
                Event::Quit { .. } => self.open = false,
                Event::Window {
                    window_id,
                    win_event,
                    ..
                } if window_id == id => match win_event {
                    WindowEvent::CloseRequested => self.open = false,
                    WindowEvent::Exposed
                    | WindowEvent::Resized(..)
                    | WindowEvent::PixelSizeChanged(..)
                    | WindowEvent::Restored
                    | WindowEvent::Shown
                    | WindowEvent::DisplayChanged(..) => self.dirty = true,
                    WindowEvent::FocusLost => self.suppress_text = false,
                    _ => (),
                },
                Event::KeyDown {
                    window_id,
                    scancode,
                    keycode,
                    keymod,
                    ..
                } if window_id == id => {
                    let handled = keyboard::keydown(terminal, scancode, keycode, keymod);
                    self.suppress_text = handled.is_some();
                    if let Some(data) = handled {
                        bytes.extend(data);
                    }
                }
                Event::TextInput {
                    window_id, text, ..
                } if window_id == id => {
                    if !self.suppress_text {
                        for ch in text.chars().filter(|c| !c.is_control()) {
                            bytes.extend(terminal.encode_key(Key::Character(ch)));
                        }
                    }
                }
                Event::KeyUp { window_id, .. } if window_id == id => self.suppress_text = false,
                _ => (),
            }
        }
        Ok((self.open, bytes))
    }

    /// Render only when page contents, the visible cursor, blink or window geometry changes.
    pub fn draw(&mut self, terminal: &Terminal) -> Result<()> {
        if !self.open {
            return Ok(());
        }
        let screen = terminal.display();
        let now = Instant::now();
        let light = (now.duration_since(self.opened).as_millis() / 500) % 2 == 0;
        if self.bell_count != terminal.bell_count {
            self.bell_count = terminal.bell_count;
            self.bell_until = Some(now + Duration::from_millis(120));
            self.dirty = true;
        } else if self.bell_until.is_some_and(|end| now >= end) {
            self.bell_until = None;
            self.dirty = true;
        }
        let changed = self.snapshot.changed(&screen, light);
        if !changed && !self.dirty {
            return Ok(());
        }
        let mut dst = self
            .window
            .surface(&self.events)
            .map_err(|e| e.to_string())?;
        let (w, h) = (dst.width(), dst.height());
        if w == 0 || h == 0 {
            return Ok(());
        }
        if self
            .rgb
            .as_ref()
            .is_none_or(|s| s.width() != w || s.height() != h)
        {
            self.rgb = Some(Surface::new(w, h, PixelFormat::RGB24).map_err(|e| e.to_string())?);
        }
        let rgb = self.rgb.as_mut().expect("RGB surface initialized");
        let pitch = rgb.pitch() as usize;
        rgb.with_lock_mut(|pixels| {
            render::paint(
                &screen,
                w,
                h,
                pitch,
                pixels,
                light,
                self.bell_until.is_some(),
            )
        });
        rgb.blit(None, &mut dst, None).map_err(|e| e.to_string())?;
        dst.update_window().map_err(|e| e.to_string())?;
        self.dirty = false;
        Ok(())
    }
}
