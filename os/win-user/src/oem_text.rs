use crate::User;

pub const INTEGER_ATOM_NAME_BYTES: usize = 6;
const MAX_INTEGER_ATOM: u32 = 0xbfff;
const FIND_WINDOW_QUERY_BYTES: usize = 127;
pub const FIND_WINDOW_TEXT_BUFFER_BYTES: usize = 255;

/// KERNEL accumulates the digits of a string atom in a 16-bit word.
pub(crate) fn parse_oem_integer_atom(name: &[u8]) -> Option<u32> {
    let digits = name.strip_prefix(b"#")?;
    let mut value = 0u16;
    for &digit in digits {
        if !digit.is_ascii_digit() {
            return None;
        }
        value = value.wrapping_mul(10).wrapping_add(u16::from(digit - b'0'));
    }
    Some(u32::from(value))
}

pub(crate) fn integer_atom_name(
    atom: u32,
    output: &mut [u8; INTEGER_ATOM_NAME_BYTES],
) -> Result<&[u8], crate::Error> {
    if !(1..=MAX_INTEGER_ATOM).contains(&atom) {
        return Err(crate::Error::InvalidParameter);
    }
    let mut index = output.len();
    let mut digits = atom;
    while digits != 0 {
        index -= 1;
        output[index] = b'0' + (digits % 10) as u8;
        digits /= 10;
    }
    output[index - 1] = b'#';
    Ok(&output[index - 1..])
}

/// The two lead-byte ranges from the keyboard driver's information record.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OemLeadBytes {
    first: [u8; 2],
    second: [u8; 2],
}

impl OemLeadBytes {
    /// The empty ranges returned by the CompuData keyboard drivers.
    pub const SINGLE_BYTE: Self = Self::new([0xff, 0xfe], [0xff, 0xfe]);

    pub const fn new(first: [u8; 2], second: [u8; 2]) -> Self {
        Self { first, second }
    }

    pub(crate) fn caption_units(self, mut text: &[u8]) -> impl Iterator<Item = u16> + '_ {
        core::iter::from_fn(move || {
            let (&byte, rest) = text.split_first()?;
            text = rest;
            if self.kernel_lead_byte(byte) {
                if let Some((&trail, rest)) = text.split_first() {
                    text = rest;
                    return Some(u16::from_le_bytes([byte, trail]));
                }
                return Some(u16::from(byte));
            }
            Some(u16::from(fold_window_caption_byte(byte)))
        })
    }

    fn kernel_lead_byte(self, byte: u8) -> bool {
        let [first_start, first_end] = self.first;
        let [second_start, second_end] = self.second;
        // KERNEL.87 stops when the first range is inverted.
        first_start <= first_end
            && ((first_start..=first_end).contains(&byte)
                || (second_start..=second_end).contains(&byte))
    }

    pub(crate) fn edit_lead_byte(self, byte: u8) -> bool {
        let byte = byte as i8;
        let [first_start, first_end] = self.first.map(|byte| byte as i8);
        let second_start = self.second[0] as i8;
        // USER.51 compares signed bytes and reuses the first upper bound.
        (first_start..=first_end).contains(&byte) || (second_start..=first_end).contains(&byte)
    }
}

impl User {
    /// Supply the first and second lead-byte ranges reported by the keyboard adapter.
    pub fn set_oem_lead_bytes(&mut self, lead_bytes: OemLeadBytes) {
        self.oem_lead_bytes = lead_bytes;
    }

    pub fn sys_has_kanji(&self) -> bool {
        self.oem_lead_bytes != OemLeadBytes::SINGLE_BYTE
    }

    pub fn is_two_byte_char_prefix(&self, character: u32) -> bool {
        self.oem_lead_bytes.edit_lead_byte(character as u8)
    }

    /// Compare captions using the active keyboard profile's character boundaries.
    pub fn caption_matches(&self, left: &[u8], right: &[u8]) -> bool {
        left.len() == right.len()
            && self.oem_lead_bytes.caption_units(left).eq(self.oem_lead_bytes.caption_units(right))
    }

    /// Apply the OEM query limit and GetWindowText buffer size before comparing.
    pub fn find_window_caption_matches(&self, text: &[u8], query: &[u8]) -> bool {
        self.caption_matches(
            &text[..text.len().min(FIND_WINDOW_TEXT_BUFFER_BYTES - 1)],
            &query[..query.len().min(FIND_WINDOW_QUERY_BYTES)],
        )
    }
}

pub fn fold_window_caption_byte(byte: u8) -> u8 {
    match byte {
        b'A'..=b'Z' | 0xc0..=0xde => byte + 0x20,
        _ => byte,
    }
}
