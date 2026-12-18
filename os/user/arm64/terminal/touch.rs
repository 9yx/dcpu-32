//! Himax sends ten stable slots. Commit only complete, checksum-valid frames.
type Point = (u16, u16);
type Slots = [Option<Point>; 10];

#[derive(Debug, PartialEq)]
pub enum Event {
    Tap(Point),
    Up,
    Down,
}

#[derive(Default)]
pub struct Contacts {
    slots: Slots,
    tap: Option<Point>,
    pair: Option<(usize, usize, u16, u16)>,
    blocked: bool,
    pub last: Option<Point>,
}

fn decode(data: &[u8; 68]) -> Option<Slots> {
    if data.iter().fold(0u8, |s, b| s.wrapping_add(*b)) != 0 || data.iter().all(|b| *b == 0) {
        return None;
    }
    let count = if data[52] == 255 { 0 } else { data[52] & 15 };
    let mut slots = [None; 10];
    for (slot, p) in slots.iter_mut().zip(data[..40].chunks_exact(4)) {
        let x = u16::from_be_bytes([p[0], p[1]]);
        let y = u16::from_be_bytes([p[2], p[3]]);
        if x < 1200 && y < 2000 {
            *slot = Some((x, y));
        } else if (x, y) != (u16::MAX, u16::MAX) {
            return None;
        }
    }
    (slots.iter().flatten().count() == count as usize).then_some(slots)
}

impl Contacts {
    pub fn sample(&mut self, data: &[u8; 68]) -> Option<Event> {
        let slots = decode(data)?;
        let idle = self.slots.iter().all(Option::is_none);
        self.slots = slots;
        let mut active = slots.iter().enumerate().filter_map(|(i, p)| p.map(|p| (i, p)));
        let Some((a, first)) = active.next() else {
            self.pair = None;
            self.blocked = false;
            // A second finger can land in a later frame. Commit taps only on release.
            return self.tap.take().map(Event::Tap);
        };
        if self.blocked { return None; }
        let Some((b, second)) = active.next() else {
            if idle {
                self.last = Some(first);
                self.tap = Some(first);
            }
            if self.pair.is_some() { self.blocked = true; }
            return None;
        };
        self.tap = None;
        let (i, j, y1, y2) = *self.pair.get_or_insert((a, b, first.1, second.1));
        if active.next().is_some() || (a, b) != (i, j) {
            self.blocked = true;
            return None;
        }
        // One selection step per 96 panel pixels, requiring both fingers to move.
        let dy = [first.1 as i32 - y1 as i32, second.1 as i32 - y2 as i32];
        let event = if dy.iter().all(|&v| v >= 96) {
            Event::Down
        } else if dy.iter().all(|&v| v <= -96) {
            Event::Up
        } else {
            return None;
        };
        self.pair = Some((a, b, first.1, second.1));
        Some(event)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn frame(points: &[(usize, u16)]) -> [u8; 68] {
        let mut data = [255; 68];
        data[52] = points.len() as u8;
        for &(i, y) in points {
            let [hi, lo] = y.to_be_bytes();
            data[4*i..4*i+4].copy_from_slice(&[0, i as u8, hi, lo]);
        }
        data[67] = data[..67].iter().fold(0u8, |s, v| s.wrapping_sub(*v));
        data
    }

    #[test]
    fn one_press_until_valid_release() {
        let mut c = Contacts::default();
        let mut bad = frame(&[]);
        bad[56] ^= 1;
        for b in [frame(&[(9,1999)]), bad, [0;68], [255;68], frame(&[(9,2000)])] {
            assert_eq!(c.sample(&b), None);
        }
        assert_eq!(c.sample(&frame(&[])), Some(Event::Tap((9,1999))));
        assert_eq!(c.sample(&frame(&[])), None);
    }

    #[test]
    fn scroll_requires_two_stable_slots_and_cancels_tap() {
        let mut c = Contacts::default();
        let mut send = |points: &[_]| c.sample(&frame(points));
        assert_eq!(send(&[(1,100)]), None);
        assert_eq!(send(&[(1,100),(9,500)]), None);
        assert_eq!(send(&[(1,200),(9,490)]), None);
        assert_eq!(send(&[(1,200),(9,596)]), Some(Event::Down));
        assert_eq!(send(&[(1,104),(9,500)]), Some(Event::Up));
        assert_eq!(send(&[(2,300),(9,700)]), None);
        assert_eq!(send(&[(2,300)]), None);
        assert_eq!(send(&[]), None);
        let all = frame(&core::array::from_fn::<_,10,_>(|i| (i, 40)));
        assert_eq!(decode(&all).unwrap().iter().flatten().count(), 10);
        assert_eq!(c.sample(&all), None);
        assert_eq!(c.sample(&frame(&[])), None);
    }
}
