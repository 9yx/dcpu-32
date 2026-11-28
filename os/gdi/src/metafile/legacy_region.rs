use super::legacy::{signed, word, Error};
use crate::Rect;

/// A region object in a Windows 1.01 OEM 06FF record.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RegionObject<'a> {
    bands: &'a [u8],
}

impl<'a> RegionObject<'a> {
    pub(super) fn parse(payload: &'a [u8]) -> Result<Self, Error> {
        // GDI s1:41ca initializes the 20-byte region header. GDI s13:11b4
        // copies that header and its bands as the object definition.
        let (header, bands) = payload.split_at_checked(20).ok_or(Error::InvalidRegion)?;
        if word(header, 2) != 5 || usize::from(word(header, 8)) != payload.len() {
            return Err(Error::InvalidRegion);
        }
        let mut bytes = bands;
        let mut previous_bottom = i32::MIN;
        for _ in 0..word(header, 10) {
            let (band, tail) = take_band(bytes).ok_or(Error::InvalidRegion)?;
            if band.top < previous_bottom || band.top >= band.bottom {
                return Err(Error::InvalidRegion);
            }
            previous_bottom = band.bottom;
            let mut previous_right = i32::MIN;
            for rect in band.rectangles() {
                if rect.left < previous_right || rect.is_empty() {
                    return Err(Error::InvalidRegion);
                }
                previous_right = rect.right;
            }
            bytes = tail;
        }
        if !bytes.is_empty() {
            return Err(Error::InvalidRegion);
        }
        Ok(Self { bands })
    }

    pub fn rectangles(self) -> impl Iterator<Item = Rect> + 'a {
        let mut bytes = self.bands;
        core::iter::from_fn(move || {
            let (band, tail) = take_band(bytes)?;
            bytes = tail;
            Some(band)
        })
        .flat_map(Band::rectangles)
    }
}

struct Band<'a> {
    top: i32,
    bottom: i32,
    intervals: &'a [u8],
}

impl<'a> Band<'a> {
    fn rectangles(self) -> impl Iterator<Item = Rect> + 'a {
        self.intervals.chunks_exact(4).map(move |interval| {
            Rect::new(
                signed(interval, 0),
                self.top,
                signed(interval, 2),
                self.bottom,
            )
        })
    }
}

fn take_band(bytes: &[u8]) -> Option<(Band<'_>, &[u8])> {
    let prefix = bytes.get(..6)?;
    let count = word(prefix, 0);
    if count % 2 != 0 {
        return None;
    }
    let end = 6 + usize::from(count) * 2;
    let (band, tail) = bytes.split_at_checked(end)?;
    Some((
        Band {
            top: signed(prefix, 2),
            bottom: signed(prefix, 4),
            intervals: &band[6..end],
        },
        tail,
    ))
}
