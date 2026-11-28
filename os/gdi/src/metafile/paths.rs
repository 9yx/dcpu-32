use crate::{Error, Point};

#[derive(Clone, Copy)]
pub(crate) enum PathData<'a> {
    Points(&'a [Point]),
    Native(&'a [u8]),
    Oem(&'a [u8]),
}

impl<'a> PathData<'a> {
    pub(crate) fn len(self) -> usize {
        match self {
            Self::Points(points) => points.len(),
            Self::Native(bytes) => bytes.len() / 8,
            Self::Oem(bytes) => bytes.len() / 4,
        }
    }

    pub(crate) fn iter(self) -> impl Iterator<Item = Point> + Clone + 'a {
        (0..self.len()).map(move |index| match self {
            Self::Points(points) => points[index],
            Self::Native(bytes) => {
                let offset = index * 8;
                let x = i32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap());
                let y = i32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().unwrap());
                Point::new(x, y)
            }
            Self::Oem(bytes) => {
                let offset = index * 4;
                Point::new(
                    super::legacy::signed(bytes, offset),
                    super::legacy::signed(bytes, offset + 2),
                )
            }
        })
    }

    pub(super) fn trailing_len(self) -> Result<usize, Error> {
        self.len().checked_mul(8).ok_or(Error::Overflow)
    }

    pub(super) fn write(self, bytes: &mut [u8]) {
        for (out, point) in bytes.chunks_exact_mut(8).zip(self.iter()) {
            out[..4].copy_from_slice(&point.x.to_le_bytes());
            out[4..].copy_from_slice(&point.y.to_le_bytes());
        }
    }
}
