//! SDL3 presentation of the monochrome video signal from the Hercules card.
use dcpu32::{board::Board, hgc::{Hgc, Intensity}};
use sdl3::event::{Event, WindowEvent};
use sdl3::keyboard::{Keycode, Mod, Scancode};
use sdl3::mouse::{MouseButton, MouseUtil};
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
    mouse: MouseUtil,
    surface: Option<Surface<'static>>,
    next_refresh: Instant,
    buttons: u8,
    warp_echo: Option<((f32, f32), Instant)>,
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
            mouse: sdl.mouse(),
            surface: None,
            next_refresh: Instant::now(),
            buttons: 0,
            warp_echo: None,
        })
    }

    pub fn update(&mut self, board: &mut Board) -> io::Result<bool> {
        let mut redraw = Instant::now() >= self.next_refresh;
        for event in self.events.poll_iter().take(256) {
            if closes(&event) {
                return Ok(false);
            }
            let window_id = self.window.id();
            if let Some((key, scan, modifiers)) = keyboard_sample(&event, window_id) {
                board.receive_key(key, scan, modifiers);
            }
            if matches!(event, Event::MouseMotion { .. } | Event::MouseButtonDown { .. } | Event::MouseButtonUp { .. }) {
                if matches!(event, Event::MouseMotion { window_id: id, which: 0, .. } if id == window_id) {
                    if let Some((at, expires)) = self.warp_echo.take() {
                        if Instant::now() <= expires && is_warp_echo(&event, at) {
                            continue;
                        }
                    }
                }
                if let Some((x, y, action)) = pointer_sample(
                    &event, window_id, self.window.size(), self.window.size_in_pixels(), &mut self.buttons,
                ) {
                    board.receive_pointer(x, y, action, self.buttons);
                }
            }
            redraw |= exposes(&event);
        }
        if let Some(point) = board.take_pointer_warp() {
            if self.window.has_mouse_focus() {
                if let Some(at) = window_pointer_position(point, self.window.size(), self.window.size_in_pixels()) {
                    self.mouse.warp_mouse_in_window(&self.window, at.0, at.1);
                    self.warp_echo = Some((at, Instant::now() + Duration::from_millis(100)));
                }
            }
        }
        if redraw {
            self.present(board.hgc().unwrap())?;
            self.next_refresh = Instant::now() + REFRESH;
        }
        Ok(true)
    }

    pub fn show_final(&mut self, card: &Hgc) -> io::Result<()> {
        self.present(card)?;
        loop {
            let event = self.events.wait_event();
            if closes(&event) || matches!(event, Event::KeyDown { keycode: Some(Keycode::Escape | Keycode::Return), .. }) {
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
        let viewport = viewport(w, h);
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

fn viewport(width: u32, height: u32) -> Rect {
    let w = width.min(height * 4 / 3).max(1);
    let h = height.min(width * 3 / 4).max(1);
    Rect::new(((width - w) / 2) as i32, ((height - h) / 2) as i32, w, h)
}

fn window_pointer_position(
    (x, y): (u16, u16),
    (width, height): (u32, u32),
    (pixel_width, pixel_height): (u32, u32),
) -> Option<(f32, f32)> {
    if width == 0 || height == 0 || pixel_width == 0 || pixel_height == 0 {
        return None;
    }
    let area = viewport(pixel_width, pixel_height);
    let scale = |pos: u16, max: u16, start, extent: u32, logical, pixels| {
        let ratio = logical as f32 / pixels as f32;
        let first = start as f32 * ratio;
        let span = (extent - 1) as f32 * ratio;
        let at = first + f32::from(pos) * span / f32::from(max);
        let (low, high) = (first.ceil(), (first + span).floor());
        if low <= high { at.round().clamp(low, high) } else { at }
    };
    Some((
        scale(x, 719, area.x(), area.width(), width, pixel_width),
        scale(y, 347, area.y(), area.height(), height, pixel_height),
    ))
}

fn is_warp_echo(event: &Event, (x, y): (f32, f32)) -> bool {
    matches!(*event, Event::MouseMotion { x: event_x, y: event_y, xrel: 0.0, yrel: 0.0, .. }
        if (event_x - x).abs() <= 1.0 && (event_y - y).abs() <= 1.0)
}

fn pointer_sample(
    event: &Event,
    monitor_id: u32,
    logical: (u32, u32),
    pixels: (u32, u32),
    buttons: &mut u8,
) -> Option<(u16, u16, u8)> {
    let (window, x, y, edge) = match *event {
        Event::MouseMotion { window_id, x, y, .. } => (window_id, x, y, None),
        Event::MouseButtonDown { window_id, x, y, mouse_btn, .. } => (window_id, x, y, Some((mouse_btn, true))),
        Event::MouseButtonUp { window_id, x, y, mouse_btn, .. } => (window_id, x, y, Some((mouse_btn, false))),
        _ => return None,
    };
    if window != monitor_id || logical.0 == 0 || logical.1 == 0 || pixels.0 == 0 || pixels.1 == 0
        || !x.is_finite() || !y.is_finite()
    {
        return None;
    }
    let area = viewport(pixels.0, pixels.1);
    let x = x * pixels.0 as f32 / logical.0 as f32 - area.x() as f32;
    let y = y * pixels.1 as f32 / logical.1 as f32 - area.y() as f32;
    let inside = x >= 0.0 && x < area.width() as f32 && y >= 0.0 && y < area.height() as f32;
    if !inside && (*buttons == 0 || edge.is_some_and(|(_, pressed)| pressed)) {
        return None;
    }
    let action = if let Some((button, pressed)) = edge {
        let index = match button {
            MouseButton::Left => 0,
            MouseButton::Right => 1,
            MouseButton::Middle => 2,
            _ => return None,
        };
        let bit = 1 << index;
        if pressed {
            *buttons |= bit;
        } else {
            if *buttons & bit == 0 {
                return None;
            }
            *buttons &= !bit;
        }
        1 + 2 * index + u8::from(!pressed)
    } else {
        0
    };
    let scale = |pos: f32, extent: u32, max: u16| {
        let edge = (extent - 1) as f32;
        (pos.clamp(0.0, edge) * f32::from(max) / edge.max(1.0)) as u16
    };
    Some((scale(x, area.width(), 719), scale(y, area.height(), 347), action))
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

fn keyboard_sample(event: &Event, monitor_id: u32) -> Option<(u8, u8, u8)> {
    let (window_id, scancode, modifiers, released) = match *event {
        Event::KeyDown { window_id, scancode: Some(scan), keymod, .. } => (window_id, scan, keymod, false),
        Event::KeyUp { window_id, scancode: Some(scan), keymod, .. } => (window_id, scan, keymod, true),
        _ => return None,
    };
    if window_id != monitor_id {
        return None;
    }
    let (key, scan) = pc_key(scancode)?;
    let shift = modifiers.intersects(Mod::LSHIFTMOD | Mod::RSHIFTMOD);
    let control = modifiers.intersects(Mod::LCTRLMOD | Mod::RCTRLMOD);
    Some((key, scan | (u8::from(released) << 7), u8::from(shift) | (u8::from(control) << 1)))
}

fn pc_key(scancode: Scancode) -> Option<(u8, u8)> {
    use Scancode::*;
    const LETTER_SCANS: [u8; 26] = [
        0x1e, 0x30, 0x2e, 0x20, 0x12, 0x21, 0x22, 0x23, 0x17, 0x24, 0x25, 0x26, 0x32,
        0x31, 0x18, 0x19, 0x10, 0x13, 0x1f, 0x14, 0x16, 0x2f, 0x11, 0x2d, 0x15, 0x2c,
    ];
    let code = scancode as i32;
    if (A as i32..=Z as i32).contains(&code) {
        let letter = (code - A as i32) as usize;
        return Some((b'A' + letter as u8, LETTER_SCANS[letter]));
    }
    if (_1 as i32..=_9 as i32).contains(&code) {
        let digit = (code - _1 as i32) as u8;
        return Some((b'1' + digit, 2 + digit));
    }
    if (F1 as i32..=F10 as i32).contains(&code) {
        let function = (code - F1 as i32) as u8;
        return Some((0x70 + function, 0x3b + function));
    }
    Some(match scancode {
        _0 => (b'0', 0x0b),
        Escape => (0x1b, 0x01),
        Return | KpEnter => (0x0d, 0x1c),
        Backspace => (0x08, 0x0e),
        Tab => (0x09, 0x0f),
        Space => (0x20, 0x39),
        LShift => (0x10, 0x2a),
        RShift => (0x10, 0x36),
        LCtrl | RCtrl => (0x11, 0x1d),
        LAlt | RAlt => (0x12, 0x38),
        CapsLock => (0x14, 0x3a),
        NumLockClear => (0x90, 0x45),
        ScrollLock => (0x91, 0x46),
        F11 => (0x7a, 0x57),
        F12 => (0x7b, 0x58),
        Home => (0x24, 0x47),
        Up => (0x26, 0x48),
        PageUp => (0x21, 0x49),
        Left => (0x25, 0x4b),
        Right => (0x27, 0x4d),
        End => (0x23, 0x4f),
        Down => (0x28, 0x50),
        PageDown => (0x22, 0x51),
        Insert => (0x2d, 0x52),
        Delete => (0x2e, 0x53),
        Semicolon => (0xba, 0x27),
        Equals => (0xbb, 0x0d),
        Comma => (0xbc, 0x33),
        Minus => (0xbd, 0x0c),
        Period => (0xbe, 0x34),
        Slash => (0xbf, 0x35),
        Grave => (0xc0, 0x29),
        LeftBracket => (0xdb, 0x1a),
        Backslash => (0xdc, 0x2b),
        RightBracket => (0xdd, 0x1b),
        Apostrophe => (0xde, 0x28),
        _ => return None,
    })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guest_pointer_warp_uses_the_viewport_and_ignores_only_its_stationary_echo() {
        let logical = (600, 300);
        let pixels = (1200, 600);
        assert_eq!(window_pointer_position((0, 0), logical, pixels), Some((100.0, 0.0)));
        assert_eq!(window_pointer_position((719, 347), logical, pixels), Some((499.0, 299.0)));
        assert_eq!(window_pointer_position((0, 0), logical, (0, 0)), None);
        let motion = |x, xrel| Event::MouseMotion {
            timestamp: 0, window_id: 3, which: 0, mousestate: sdl3::mouse::MouseState::from_sdl_state(0),
            x, y: 120.0, xrel, yrel: 0.0,
        };
        assert!(is_warp_echo(&motion(200.0, 0.0), (200.0, 120.0)));
        assert!(!is_warp_echo(&motion(200.0, 1.0), (200.0, 120.0)));
        assert!(!is_warp_echo(&motion(204.0, 0.0), (200.0, 120.0)));
    }

    #[test]
    fn pointer_uses_the_rendered_viewport_and_keeps_drag_releases() {
        let button = |pressed, x, y| {
            if pressed {
                Event::MouseButtonDown { timestamp: 0, window_id: 3, which: 0, mouse_btn: MouseButton::Left, clicks: 1, x, y }
            } else {
                Event::MouseButtonUp { timestamp: 0, window_id: 3, which: 0, mouse_btn: MouseButton::Left, clicks: 1, x, y }
            }
        };
        let mut buttons = 0;
        let logical = (600, 300);
        let pixels = (1200, 600);
        assert_eq!(pointer_sample(&button(true, 99.0, 0.0), 3, logical, pixels, &mut buttons), None);
        assert_eq!(pointer_sample(&button(true, 100.0, 0.0), 4, logical, pixels, &mut buttons), None);
        assert_eq!(pointer_sample(&button(true, 100.0, 0.0), 3, logical, pixels, &mut buttons), Some((0, 0, 1)));
        assert_eq!(buttons, 1);
        assert_eq!(pointer_sample(&button(false, 600.0, 300.0), 3, logical, pixels, &mut buttons), Some((719, 347, 2)));
        assert_eq!(buttons, 0);
    }

    #[test]
    fn only_the_monitor_receives_pc_key_transitions() {
        let event = Event::KeyDown {
            timestamp: 0, window_id: 3, keycode: None, scancode: Some(Scancode::Return),
            keymod: Mod::RSHIFTMOD | Mod::LCTRLMOD, repeat: false, which: 0, raw: 0,
        };
        assert!(!closes(&event));
        assert_eq!(keyboard_sample(&event, 3), Some((0x0d, 0x1c, 3)));
        assert_eq!(keyboard_sample(&event, 4), None);
        let release = Event::KeyUp {
            timestamp: 0, window_id: 3, keycode: None, scancode: Some(Scancode::A),
            keymod: Mod::NOMOD, repeat: false, which: 0, raw: 0,
        };
        assert_eq!(keyboard_sample(&release, 3), Some((0x41, 0x9e, 0)));
        assert_eq!(pc_key(Scancode::Unknown), None);
    }
}
