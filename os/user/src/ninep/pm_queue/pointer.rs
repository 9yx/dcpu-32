use dcpu32_gpi::pointer::{system_masks, DESKTOP_MASK_BYTES};

pub const SYSTEM_POINTER: u32 = 1 << 31;
pub const SHARED_POINTER: u32 = 1 << 30;
pub const POINTER_SHAPE_BYTES: usize = 8 + DESKTOP_MASK_BYTES * 2;
pub(crate) const SET_ENGINE_POINTER: u32 = 131;
pub const SET_POINTER_BYTES: usize = 12 + POINTER_SHAPE_BYTES;

/// Desktop pointer image in device format, with bottom-up DWORD scanlines.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct PointerShape {
    pub hotspot: [i16; 2],
    pub mouse: bool,
    pub masks: [u8; DESKTOP_MASK_BYTES * 2],
}

impl PointerShape {
    pub fn system(id: i16) -> Option<Self> {
        let (hotspot, mouse, masks) = system_masks(id)?;
        Some(Self { hotspot: [hotspot.x as i16, hotspot.y as i16], mouse, masks })
    }

    pub fn decode(bytes: &[u8; POINTER_SHAPE_BYTES]) -> Option<Self> {
        let hotspot = [
            i16::from_le_bytes(bytes[..2].try_into().unwrap()),
            i16::from_le_bytes(bytes[2..4].try_into().unwrap()),
        ];
        let mouse = match bytes[4..8] {
            [0, 0, 0, 0] => false,
            [1, 0, 0, 0] => true,
            _ => return None,
        };
        Some(Self { hotspot, mouse, masks: bytes[8..].try_into().unwrap() })
    }

    fn encode(self) -> [u8; POINTER_SHAPE_BYTES] {
        let mut bytes = [0; POINTER_SHAPE_BYTES];
        bytes[..2].copy_from_slice(&self.hotspot[0].to_le_bytes());
        bytes[2..4].copy_from_slice(&self.hotspot[1].to_le_bytes());
        bytes[4] = u8::from(self.mouse);
        bytes[8..].copy_from_slice(&self.masks);
        bytes
    }

    pub fn words(self) -> [u32; POINTER_SHAPE_BYTES / 4] {
        let bytes = self.encode();
        let words = bytes.as_chunks::<4>().0;
        core::array::from_fn(|index| u32::from_le_bytes(words[index]))
    }

    pub fn engine_request(shape: Option<Self>) -> [u8; SET_POINTER_BYTES] {
        let mut record = [0; SET_POINTER_BYTES];
        let present = u32::from(shape.is_some());
        record[..12].copy_from_slice(&super::window_relation(SET_ENGINE_POINTER, 1, present));
        if let Some(shape) = shape {
            record[12..].copy_from_slice(&shape.encode());
        }
        record
    }

    pub fn set_request(self, desktop: u32, handle: u32) -> [u8; SET_POINTER_BYTES] {
        let mut record = [0; SET_POINTER_BYTES];
        record[..12].copy_from_slice(&super::window_relation(super::SET_POINTER, desktop, handle));
        record[12..].copy_from_slice(&self.encode());
        record
    }
}
