use dcpu32_gdi::{DcHandle, DeviceProfile, Gdi};

use crate::{
    masked_image::MaskedImage,
    resources::{display_bitmap_divisor, find_display_entry, ResourceId, Resources},
    Error, Point, User,
};

const RT_ICON: ResourceId<'static> = ResourceId::Number(3);
const BASE_SIZE: i32 = 64;
pub(crate) const MAX_ICONS: usize = 16;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(transparent)]
pub struct IconHandle(u32);

impl IconHandle {
    pub(crate) const fn from_raw(raw: u32) -> Self {
        Self(raw)
    }

    pub const fn raw(self) -> u32 {
        self.0
    }
}

/// The display's nominal size of a scaled Windows 1.x icon.
pub const fn icon_size(profile: DeviceProfile) -> Point {
    let side = BASE_SIZE / display_bitmap_divisor(profile) as i32;
    Point::new(side, side)
}

impl User {
    /// Load a named or numbered icon. Look in the display module for defaults.
    pub fn load_icon(
        &mut self,
        application: Option<&Resources<'_>>,
        display_driver: Option<&Resources<'_>>,
        id: ResourceId<'_>,
        profile: DeviceProfile,
    ) -> Result<Option<IconHandle>, Error> {
        let Some(entry) = find_display_entry(application, display_driver, RT_ICON, id)?
        else {
            return Ok(None);
        };
        let (icon, _) = MaskedImage::parse(entry, 1, display_bitmap_divisor(profile) == 2)?;
        let index = if let Some(index) = self
            .icons
            .iter()
            .position(|item| item.as_ref() == Some(&icon))
        {
            index
        } else {
            let index = self
                .icons
                .iter()
                .position(Option::is_none)
                .ok_or(Error::Capacity)?;
            self.icons[index] = Some(icon);
            index
        };
        Ok(Some(IconHandle(index as u32 + 1)))
    }

    pub fn icon_dimensions(&self, icon: IconHandle) -> Result<Point, Error> {
        Ok(self.icon(icon)?.dimensions())
    }

    pub fn draw_icon(
        &self,
        icon: IconHandle,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
        at: Point,
    ) -> Result<(), Error> {
        let icon = self.icon(icon)?;
        icon.draw(gdi, dc, icon.bounds_at(at).ok_or(Error::InvalidParameter)?)?;
        Ok(())
    }

    pub(crate) fn icon(&self, handle: IconHandle) -> Result<&MaskedImage, Error> {
        self.icons
            .get(handle.0.wrapping_sub(1) as usize)
            .and_then(Option::as_ref)
            .ok_or(Error::InvalidResource)
    }
}
