//! Playback of recorded GDI operations.

use crate::Error;

pub mod legacy;
mod legacy_playback;
mod legacy_region;
mod legacy_transfer;
mod native;
mod output;
mod paths;
mod regions;
mod selection;
mod transfers;

pub(crate) use native::{Command, Store};
pub use native::{MetafileBitsHandle, MetafileHandle};
pub use output::{MetafileDevice, MetafileOutput};
pub(crate) use paths::PathData;
pub(crate) use regions::{RegionData, RegionRecord};
pub(crate) use selection::{PatternData, RecordedBrush};
pub(crate) use transfers::{BlitBitmap, BlitRecord};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LegacyPlaybackError {
    Malformed(legacy::Error),
    Unsupported(u16),
    Drawing(Error),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ColorRef, Gdi, PenHandle, Point};

    #[test]
    fn replay_validated_lines_and_reject_opaque_opcode_before_drawing() {
        // The OEM header size has a two-word bias. Records contain Pascal
        // stack order arguments, y before x for the two line operations.
        let mut stream = [
            2, 0, 5, 0, 0, 0, 12, 0, 0, 0, 4, 0, 0, 0, 4, 0, 0x14, 0x02, 1, 0, 0, 0, 4, 0, 0x13,
            0x02, 1, 0, 4, 0, 2, 0, 0, 0,
        ];
        let mut imported = stream;
        let mut surface = [0; 8];
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_bitmap(4, 2, &mut surface).unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        gdi.select_pen(dc, PenHandle::WHITE).unwrap();
        let commands = legacy::Metafile::parse(&stream).unwrap();
        gdi.play_legacy_metafile(dc, commands).unwrap();
        gdi.play_legacy_metafile(dc, commands).unwrap();
        assert_eq!(gdi.current_position(dc), Ok(Point::new(4, 1)));
        assert_eq!(
            gdi.bitmap_pixels(bitmap).unwrap()[4..],
            [ColorRef::WHITE.raw(); 4]
        );
        let len = imported.len();
        let handle = gdi.get_metafile(&mut imported, len).unwrap();
        assert_eq!(gdi.metafile_bytes(handle), Ok(stream.as_slice()));
        gdi.set_bitmap_pixels(bitmap, &[0; 8]).unwrap();
        gdi.play_metafile(dc, handle).unwrap();
        assert_eq!(
            gdi.bitmap_pixels(bitmap).unwrap()[4..],
            [ColorRef::WHITE.raw(); 4]
        );

        stream[24..26].copy_from_slice(&0x02ffu16.to_le_bytes());
        let mut opaque = stream;
        let commands = legacy::Metafile::parse(&stream).unwrap();
        gdi.set_bitmap_pixels(bitmap, &[0; 8]).unwrap();
        assert_eq!(
            gdi.play_legacy_metafile(dc, commands),
            Err(LegacyPlaybackError::Unsupported(0x02ff))
        );
        assert_eq!(gdi.current_position(dc), Ok(Point::new(4, 1)));
        assert_eq!(gdi.bitmap_pixels(bitmap).unwrap(), [0; 8]);
        let handle = gdi.get_metafile(&mut opaque, len).unwrap();
        assert_eq!(gdi.metafile_bytes(handle), Ok(stream.as_slice()));
        assert_eq!(gdi.play_metafile(dc, handle), Err(Error::InvalidParameter));
        assert_eq!(gdi.bitmap_pixels(bitmap).unwrap(), [0; 8]);
    }

    #[test]
    fn legacy_restore_levels_are_local_to_playback() {
        let mut stream = [
            2, 0, 5, 0, 0, 0, 13, 0, 0, 0, 4, 0, 0, 0, 2, 0, 0x1e, 0, 4, 0, 0x14, 2, 7, 0, 8, 0, 3,
            0, 0x27, 1, 1, 0, 2, 0, 0, 0,
        ];
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let outer = gdi.save_dc(dc).unwrap();
        let point = crate::Point::new(2, 3);
        gdi.move_to(dc, point).unwrap();
        gdi.play_legacy_metafile(dc, legacy::Metafile::parse(&stream).unwrap())
            .unwrap();
        assert_eq!(gdi.current_position(dc), Ok(point));
        stream[30..32].copy_from_slice(&2i16.to_le_bytes());
        assert_eq!(
            gdi.play_legacy_metafile(dc, legacy::Metafile::parse(&stream).unwrap()),
            Err(LegacyPlaybackError::Drawing(Error::InvalidParameter))
        );
        assert_eq!(gdi.current_position(dc), Ok(point));
        gdi.restore_dc(dc, outer).unwrap();
    }
}
