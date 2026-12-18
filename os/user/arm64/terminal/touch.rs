//! One press per contact. Malformed frames must never release the latch.
#[derive(Default)]
pub struct Contacts {
    held: bool,
    pub last: Option<(u16, u16)>,
}

impl Contacts {
    pub fn sample(&mut self, data: &[u8; 68]) -> Option<(u16, u16)> {
        // Ten big-endian coordinate pairs, padded widths, state and pen.
        if data.iter().fold(0u8, |s, b| s.wrapping_add(*b)) != 0 || data.iter().all(|b| *b == 0) {
            return None;
        }
        let count = if data[52] == 255 { 0 } else { data[52] & 15 };
        let mut points = data[..40].chunks_exact(4).filter_map(|p| {
            let x = u16::from_be_bytes([p[0], p[1]]);
            let y = u16::from_be_bytes([p[2], p[3]]);
            (x < 1200 && y < 2000).then_some((x, y))
        });
        let point = points.next();
        if usize::from(point.is_some()) + points.count() != count as usize {
            return None;
        }
        let was_held = self.held;
        self.held = count != 0;
        if count == 1 && !was_held {
            self.last = point;
            return point;
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn frame(count: u8) -> [u8; 68] {
        let mut b = [255; 68];
        b[52] = count;
        for i in 0..count as usize {
            b[4 * i..4 * i + 4].copy_from_slice(&[4, 175, 7, 207]);
        }
        b[67] = b[..67].iter().fold(0u8, |s, v| s.wrapping_sub(*v));
        b
    }
    #[test]
    fn one_press_until_valid_release() {
        let mut c = Contacts::default();
        assert_eq!(c.sample(&frame(1)), Some((1199, 1999)));
        let mut bad = frame(0);
        bad[56] ^= 1;
        for b in [
            bad,
            [0; 68],
            [255; 68],
            frame(1),
            frame(0),
            frame(2),
            frame(1),
            frame(0),
        ] {
            assert_eq!(c.sample(&b), None);
        }
        assert_eq!(c.sample(&frame(1)), Some((1199, 1999)));
    }
}
