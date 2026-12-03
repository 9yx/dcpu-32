//! POSIX uuencode alphabets and binary quanta, independent of file I/O.
const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

#[derive(Clone, Copy)]
pub(super) enum Format {
    Historical,
    Base64,
}

impl Format {
    pub(super) fn header(self) -> &'static [u8] {
        match self {
            Self::Historical => b"begin ",
            Self::Base64 => b"begin-base64 ",
        }
    }

    pub(super) fn line_bytes(self) -> usize {
        match self {
            Self::Historical => 45,
            Self::Base64 => 57,
        }
    }

    pub(super) fn end(self) -> &'static [u8] {
        match self {
            Self::Historical => b"`\nend\n",
            Self::Base64 => b"====\n",
        }
    }

    pub(super) fn encode_line(self, input: &[u8], output: &mut [u8; 77]) -> usize {
        let historical = matches!(self, Self::Historical);
        let mut length = 0;
        if historical {
            output[0] = b' ' + input.len() as u8;
            length = 1;
        }
        for chunk in input.chunks(3) {
            let a = chunk[0];
            let b = chunk.get(1).copied().unwrap_or(0);
            let c = chunk.get(2).copied().unwrap_or(0);
            let groups = [a >> 2, ((a << 4) | (b >> 4)) & 63, ((b << 2) | (c >> 6)) & 63, c & 63];
            for (index, group) in groups.into_iter().enumerate() {
                output[length + index] = match self {
                    Self::Historical if group == 0 => b'`',
                    Self::Historical => b' ' + group,
                    Self::Base64 if index > chunk.len() => b'=',
                    Self::Base64 => BASE64[usize::from(group)],
                };
            }
            length += 4;
        }
        output[length] = b'\n';
        length + 1
    }
}

fn historical_value(byte: u8) -> Option<u8> {
    match byte {
        b' '..=b'_' => Some(byte - b' '),
        b'`' => Some(0),
        _ => None,
    }
}

pub(super) fn decode_historical(line: &[u8], output: &mut [u8; 45]) -> Option<usize> {
    let (&count, body) = line.split_first()?;
    let count = usize::from(historical_value(count)?);
    if count > output.len() || body.len() != count.div_ceil(3) * 4 {
        return None;
    }
    for (group, dest) in body.chunks_exact(4).zip(output[..count].chunks_mut(3)) {
        let bytes = unpack([
            historical_value(group[0])?, historical_value(group[1])?,
            historical_value(group[2])?, historical_value(group[3])?,
        ]);
        dest.copy_from_slice(&bytes[..dest.len()]);
    }
    Some(count)
}

fn unpack([a, b, c, d]: [u8; 4]) -> [u8; 3] {
    [(a << 2) | (b >> 4), (b << 4) | (c >> 2), (c << 6) | d]
}

pub(super) struct Base64Decoder {
    digits: [u8; 4],
    used: usize,
    padded: bool,
}

impl Base64Decoder {
    pub(super) fn new() -> Self {
        Self { digits: [0; 4], used: 0, padded: false }
    }

    pub(super) fn push(&mut self, byte: u8) -> Option<Option<([u8; 3], usize)>> {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => 64,
            _ => return Some(None),
        };
        if self.padded || (self.used < 2 && value == 64) {
            return None;
        }
        self.digits[self.used] = value;
        self.used += 1;
        if self.used != 4 {
            return Some(None);
        }
        self.used = 0;
        let [a, b, c, d] = self.digits;
        let (digits, count) = match (c, d) {
            (64, 64) => ([a, b, 0, 0], 1),
            (64, _) => return None,
            (c, 64) => ([a, b, c, 0], 2),
            (c, d) => ([a, b, c, d], 3),
        };
        self.padded = count != 3;
        Some(Some((unpack(digits), count)))
    }

    pub(super) fn complete(&self) -> bool {
        self.used == 0
    }
}
