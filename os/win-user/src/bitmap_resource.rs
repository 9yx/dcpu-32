use dcpu32_gdi::{BitmapHandle, BitmapInfo, DeviceProfile, Gdi};

use crate::{
    resources::{display_bitmap_divisor, find_display_resource, ResourceId, Resources},
    Error,
};

const RT_BITMAP: ResourceId<'static> = ResourceId::Number(2);
const HEADER_BYTES: usize = 16;

/// A Windows 1.x RT_BITMAP prefix and its bounded packed raster.
#[derive(Clone, Copy, Debug)]
pub struct BitmapResource<'a> {
    info: BitmapInfo,
    bits: &'a [u8],
    scale: bool,
}

impl BitmapResource<'_> {
    fn dimensions(self, profile: DeviceProfile) -> (u32, u32) {
        let divisor = if self.scale {
            display_bitmap_divisor(profile)
        } else {
            1
        };
        (self.info.width / divisor, self.info.height / divisor)
    }

    /// Describe the realized bitmap and its required storage.
    pub fn info(self, profile: DeviceProfile) -> Result<BitmapInfo, Error> {
        let (width, height) = self.dimensions(profile);
        if width == 0 || height == 0 {
            return Ok(BitmapInfo::new(1, 1, 1)?);
        }
        if (width, height) == (self.info.width, self.info.height) {
            return Ok(self.info);
        }
        Ok(BitmapInfo::with_format(
            width,
            height,
            self.info.planes,
            self.info.bits_per_pixel,
        )?)
    }

    /// Load a new GDI bitmap using storage owned by the calling application.
    pub fn create<'a>(
        self,
        profile: DeviceProfile,
        gdi: &mut Gdi<'a>,
        storage: &'a mut [u8],
    ) -> Result<BitmapHandle, Error> {
        let (width, height) = self.dimensions(profile);
        if width == 0 || height == 0 {
            return Ok(BitmapHandle::STOCK_MONOCHROME);
        }
        if (width, height) == (self.info.width, self.info.height) {
            return Ok(gdi.create_device_bitmap_indirect(
                self.info,
                Some(self.bits),
                storage,
            )?);
        }
        Ok(gdi.create_scaled_packed_bitmap(self.info, self.bits, width, height, storage)?)
    }
}

pub fn bitmap_resource<'a>(
    resources: &Resources<'a>,
    id: ResourceId<'_>,
) -> Result<Option<BitmapResource<'a>>, Error> {
    let Some(data) = resources
        .find(RT_BITMAP, id)
        .map_err(|_| Error::InvalidResource)?
    else {
        return Ok(None);
    };
    parse_bitmap(data).map(Some)
}

fn parse_bitmap(data: &[u8]) -> Result<BitmapResource<'_>, Error> {
    let (header, bits) = data
        .split_at_checked(HEADER_BYTES)
        .ok_or(Error::InvalidResource)?;
    let word = |index| u32::from(u16::from_le_bytes([header[index], header[index + 1]]));
    if header[0] != 2 || word(2) != 0 {
        return Err(Error::InvalidResource);
    }
    let width_bytes = word(8);
    let mut info = BitmapInfo::with_format(
        word(4),
        word(6),
        u32::from(header[10]),
        u32::from(header[11]),
    )
    .map_err(|_| Error::InvalidResource)?;
    if width_bytes < info.width_bytes || width_bytes & 1 != 0 {
        return Err(Error::InvalidResource);
    }
    info.width_bytes = width_bytes;
    let length = info.packed_len().map_err(|_| Error::InvalidResource)?;
    let bits = bits.get(..length).ok_or(Error::InvalidResource)?;
    Ok(BitmapResource {
        info,
        bits,
        scale: header[1] != 0,
    })
}

/// Use the application's resource first, then the display driver's defaults.
/// With no application module, look directly in the driver.
pub fn load_bitmap<'a>(
    application: Option<&Resources<'_>>,
    display_driver: Option<&Resources<'_>>,
    id: ResourceId<'_>,
    profile: DeviceProfile,
    gdi: &mut Gdi<'a>,
    storage: &'a mut [u8],
) -> Result<Option<BitmapHandle>, Error> {
    let Some(data) = find_display_resource(application, display_driver, RT_BITMAP, id)? else {
        return Ok(None);
    };
    Ok(Some(parse_bitmap(data)?.create(profile, gdi, storage)?))
}
