use dcpu32::board::Board;
use sdl3::{
    event::Event,
    keyboard::Scancode,
    mouse::{MouseButton, MouseWheelDirection},
};

fn key(scan: Scancode) -> Option<u16> {
    use Scancode::*;
    Some(match scan {
        KpMultiply => 55,
        Kp7 => 71,
        Kp8 => 72,
        Kp9 => 73,
        KpMinus => 74,
        Kp4 => 75,
        Kp5 => 76,
        Kp6 => 77,
        KpPlus => 78,
        Kp1 => 79,
        Kp2 => 80,
        Kp3 => 81,
        Kp0 => 82,
        KpPeriod => 83,
        KpEnter => 96,
        RCtrl => 97,
        KpDivide => 98,
        PrintScreen => 99,
        RAlt => 100,
        Home => 102,
        Up => 103,
        PageUp => 104,
        Left => 105,
        Right => 106,
        End => 107,
        Down => 108,
        PageDown => 109,
        Insert => 110,
        Delete => 111,
        LGui => 125,
        RGui => 126,
        _ => u16::from(crate::hgc_monitor::pc_key(scan)?.1),
    })
}
pub fn dispatch(e: &Event, b: &mut Board, position: impl Fn(f32, f32) -> (i32, i32)) {
    let axis = |b: &mut Board, xcode, ycode, x, y| match (x, y) {
        (0, 0) => {}
        (_, 0) => b.virtio_input_push(&[(2, xcode, x)]),
        (0, _) => b.virtio_input_push(&[(2, ycode, y)]),
        _ => b.virtio_input_push(&[(2, xcode, x), (2, ycode, y)]),
    };
    match *e {
        Event::KeyDown {
            scancode: Some(scan),
            repeat,
            ..
        } => {
            if let Some(code) = key(scan) {
                b.virtio_input_push(&[(1, code, if repeat { 2 } else { 1 })]);
            }
        }
        Event::KeyUp {
            scancode: Some(scan),
            ..
        } => {
            if let Some(code) = key(scan) {
                b.virtio_input_push(&[(1, code, 0)]);
            }
        }
        Event::MouseMotion {
            x, y, xrel, yrel, ..
        } => {
            let (ax, ay) = position(x, y);
            let mut events = [(3, 0, ax), (3, 1, ay), (0, 0, 0), (0, 0, 0)];
            let mut count = 2;
            for (code, delta) in [(0, xrel), (1, yrel)] {
                let value = delta.round() as i32;
                if value != 0 {
                    events[count] = (2, code, value);
                    count += 1;
                }
            }
            b.virtio_input_push(&events[..count]);
        }
        Event::MouseWheel {
            integer_x,
            integer_y,
            direction,
            ..
        } => {
            let sign = if matches!(direction, MouseWheelDirection::Flipped) {
                -1
            } else {
                1
            };
            axis(
                b,
                6,
                8,
                integer_x.saturating_mul(sign),
                integer_y.saturating_mul(sign),
            );
        }
        Event::MouseButtonDown {
            mouse_btn, x, y, ..
        }
        | Event::MouseButtonUp {
            mouse_btn, x, y, ..
        } => {
            let code = match mouse_btn {
                MouseButton::Left => 272,
                MouseButton::Right => 273,
                MouseButton::Middle => 274,
                MouseButton::X1 => 275,
                MouseButton::X2 => 276,
                _ => return,
            };
            let (ax, ay) = position(x, y);
            b.virtio_input_push(&[
                (3, 0, ax),
                (3, 1, ay),
                (
                    1,
                    code,
                    i32::from(matches!(e, Event::MouseButtonDown { .. })),
                ),
            ]);
        }
        _ => {}
    }
}

/// Map SDL window units through the drawable viewport into physical guest pixels.
pub fn coordinates(
    point: (f32, f32),
    window: (u32, u32),
    pixels: (u32, u32),
    viewport: sdl3::rect::Rect,
) -> (i32, i32) {
    let axis = |v: f32, win: u32, drawable: u32, origin: i32, size: u32, guest: i32| {
        let p = v as f64 * f64::from(drawable) / f64::from(win.max(1));
        (((p - f64::from(origin)) * f64::from(guest) / f64::from(size.max(1))).floor() as i32)
            .clamp(0, guest - 1)
    };
    (
        axis(
            point.0,
            window.0,
            pixels.0,
            viewport.x(),
            viewport.width(),
            2560,
        ),
        axis(
            point.1,
            window.1,
            pixels.1,
            viewport.y(),
            viewport.height(),
            1440,
        ),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hidpi_pointer_tracks_letterboxed_guest_pixels() {
        let map = |x, y| {
            coordinates(
                (x, y),
                (1280, 800),
                (2560, 1600),
                sdl3::rect::Rect::new(0, 80, 2560, 1440),
            )
        };
        assert_eq!(map(640., 400.), (1280, 720));
        assert_eq!(map(0., 0.), (0, 0));
        assert_eq!(map(1279.5, 799.), (2559, 1439));
    }
}
