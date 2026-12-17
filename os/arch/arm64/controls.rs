//! Debounced, release-to-arm input for the early console.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Key {
    Up,
    Down,
    Power,
}

pub fn decode(pon: u8, gpio5: u8) -> u8 {
    // PM6125 PON_RT_STS bits 0/1 and active-low volume-up on PMIC GPIO5.
    (pon & 3) | ((!gpio5 & 1) << 2)
}

#[derive(Default)]
pub struct Keys {
    previous: u8,
    consecutive: u8,
    armed: bool,
}

impl Keys {
    // Three identical samples at 10 ms intervals. Never repeat a held key
    // or interpret a boot chord as a command.
    pub fn sample(&mut self, bits: u8) -> Option<Key> {
        if bits != self.previous {
            self.previous = bits;
            self.consecutive = 0;
        }
        self.consecutive = self.consecutive.saturating_add(1);
        if self.consecutive != 3 {
            return None;
        }
        let armed = self.armed;
        self.armed = bits == 0;
        if !armed {
            return None;
        }
        match bits {
            1 => Some(Key::Power),
            2 => Some(Key::Down),
            4 => Some(Key::Up),
            _ => None,
        }
    }
}

pub fn clock(seconds: u64) -> [u8; 8] {
    let mut time = *b"00:00:00";
    for (i, n) in [
        (0, seconds / 3600 % 100),
        (3, seconds / 60 % 60),
        (6, seconds % 60),
    ] {
        time[i] += (n / 10) as u8;
        time[i + 1] += (n % 10) as u8;
    }
    time
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn button_levels_and_chords() {
        let mut keys = Keys::default();
        let mut emitted = Vec::new();
        for (pon, gpio, count) in [
            (1, 1, 6),
            (0, 1, 3),
            (0, 0, 1),
            (0, 1, 1),
            (0, 0, 20),
            (0, 1, 3),
            (2, 1, 3),
            (0, 1, 3),
            (3, 1, 5),
            (1, 1, 4),
            (0, 1, 3),
            (1, 1, 3),
        ] {
            for _ in 0..count {
                emitted.extend(keys.sample(decode(pon, gpio)));
            }
        }
        assert_eq!(emitted, [Key::Up, Key::Down, Key::Power]);
    }
    #[test]
    fn rollover() {
        assert_eq!(clock(3599), *b"00:59:59");
        assert_eq!(clock(3600), *b"01:00:00");
        assert_eq!(clock(86401), *b"24:00:01");
    }
}
