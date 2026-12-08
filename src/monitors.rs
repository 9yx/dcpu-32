//! Host event dispatch for the two optional graphics cards.
#[path = "virtio_input.rs"]
mod virtio_input;
use crate::{hgc_monitor, virtio_monitor};
use dcpu32::board::Board;
use sdl3::{
    event::{Event, WindowEvent},
    keyboard::Keycode,
    mouse::MouseUtil,
};
use std::{io, time::{Duration, Instant}};

pub struct Monitors<'a> {
    events: sdl3::EventPump,
    hgc: Option<hgc_monitor::Monitor>,
    gpu: Option<virtio_monitor::Monitor<'a>>,
    mouse: MouseUtil,
    buttons: u8,
    warp_echo: Option<((f32, f32), Instant)>,
    host_pointer_hidden: bool,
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
        let show_hgc = hgc && gpu.is_none();
        Ok(Some(Self {
            events: sdl.event_pump().map_err(|e| e.to_string())?,
            hgc: show_hgc.then(|| hgc_monitor::Monitor::open(&sdl)).transpose()?,
            gpu,
            mouse: sdl.mouse(),
            buttons: 0,
            warp_echo: None,
            host_pointer_hidden: false,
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
            } else if matches!(event, Event::MouseMotion { .. }) {
                self.update_pointer(board);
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
        let gpu_size = board.virtio_gpu().and_then(|gpu| gpu.scanout_size()).unwrap_or((2560, 1440));
        let pm_scanout = board.hgc().is_some() && gpu_size == (720, 348);
        if let Some(window) = gpu.filter(|_| pm_scanout).or(hgc) {
            if let Some((key, scan, modifiers)) = hgc_monitor::keyboard_sample(event, window.id()) {
                board.receive_key(key, scan, modifiers);
            }
            let warp_echo = matches!(event, Event::MouseMotion { which: 0, .. })
                && self.warp_echo.take().is_some_and(|(at, expires)| {
                    Instant::now() <= expires && hgc_monitor::is_warp_echo(event, at)
                });
            if !warp_echo {
                let pixels = window.size_in_pixels();
                let area = if gpu.is_some() {
                    fit(pixels.0, pixels.1, gpu_size)
                } else {
                    hgc_monitor::viewport(pixels.0, pixels.1)
                };
                if let Some((x, y, action)) = hgc_monitor::pointer_sample(
                    event, window.id(), window.size(), pixels, area, &mut self.buttons,
                ) {
                    board.receive_pointer(x, y, action, self.buttons);
                }
            }
        }
        // The standalone Hercules window also feeds an installed VirtIO input device.
        if let Some(window) = gpu.filter(|_| !pm_scanout).or(hgc) {
            virtio_input::dispatch(event, board, |x, y| {
                let (pw, ph) = window.size_in_pixels();
                if pw == 0 || ph == 0 { return (0, 0); }
                let viewport = if gpu.is_some() {
                    fit(pw, ph, gpu_size)
                } else {
                    hgc_monitor::viewport(pw, ph)
                };
                virtio_input::coordinates((x, y), window.size(), (pw, ph), viewport)
            });
        }
        if let Some(hgc) = &mut self.hgc {
            hgc.event(event);
        }
        if let Some(gpu) = &mut self.gpu {
            gpu.event(event);
        }
    }

    fn update_pointer(&mut self, board: &mut Board) {
        let warp = board.take_pointer_warp();
        let window = self.hgc.as_ref().map(|m| m.window()).or_else(|| {
            let gpu = self.gpu.as_ref()?;
            (board.hgc().is_some() && board.virtio_gpu()?.scanout_size() == Some((720, 348)))
                .then(|| gpu.window())
        }).filter(|window| window.has_mouse_focus()).map(|window| {
            let (width, height) = window.size_in_pixels();
            let area = if self.gpu.is_some() {
                fit(width, height, (720, 348))
            } else {
                hgc_monitor::viewport(width, height)
            };
            (window, (width, height), area)
        });
        let mouse = self.events.mouse_state();
        let hide = board.pointer_managed() && window.is_some_and(|(window, pixels, area)| {
            hgc_monitor::pointer_in_viewport(
                (mouse.x(), mouse.y()), window.size(), pixels, area,
            )
        });
        if hide != self.host_pointer_hidden {
            self.mouse.show_cursor(!hide);
            self.host_pointer_hidden = hide;
        }
        if let Some((window, at)) = window.zip(warp).and_then(|((window, pixels, area), point)| {
            hgc_monitor::window_pointer_position(point, window.size(), pixels, area)
                .map(|at| (window, at))
        }) {
            self.mouse.warp_mouse_in_window(window, at.0, at.1);
            self.warp_echo = Some((at, Instant::now() + Duration::from_millis(100)));
        }
    }

    fn draw(&mut self, board: &mut Board, force: bool) -> io::Result<()> {
        self.update_pointer(board);
        if let Some(hgc) = &mut self.hgc {
            hgc.update(board, &self.events, force)?;
        }
        if let Some(gpu) = &mut self.gpu {
            gpu.update(board.virtio_gpu_mut().expect("installed VirtIO GPU"), force)?;
        }
        Ok(())
    }
}

impl Drop for Monitors<'_> {
    fn drop(&mut self) {
        if self.host_pointer_hidden {
            self.mouse.show_cursor(true);
        }
    }
}

pub(super) fn fit(width: u32, height: u32, (source_width, source_height): (u32, u32)) -> sdl3::rect::Rect {
    let scale = (f64::from(width) / f64::from(source_width)).min(f64::from(height) / f64::from(source_height));
    let (w, h) = ((f64::from(source_width) * scale) as u32, (f64::from(source_height) * scale) as u32);
    sdl3::rect::Rect::new(((width - w) / 2) as i32, ((height - h) / 2) as i32, w, h)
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
