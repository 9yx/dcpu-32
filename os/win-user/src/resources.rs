//! USER's payload formats over resources already loaded by the caller.
pub use crate::bitmap_resource::{bitmap_resource, load_bitmap, BitmapResource};
pub use dcpu32_ne_resources::{InvalidResource, ModuleIdentity, ResourceId, Resources};
use dcpu32_ne_resources::Resource;

use crate::Error;
use dcpu32_gdi::DeviceProfile;

const RT_STRING: ResourceId<'static> = ResourceId::Number(6);

pub(crate) const fn display_bitmap_divisor(profile: DeviceProfile) -> u32 {
    match profile {
        // CDMAGDA.DRV OEMBIN 1 gives equal horizontal and vertical divisors.
        DeviceProfile::Hercules => 2,
        DeviceProfile::MemoryRgb => 1,
    }
}

/// Look in an application module, then in the display driver's resources.
pub(crate) fn find_display_resource<'a>(
    application: Option<&Resources<'a>>,
    display_driver: Option<&Resources<'a>>,
    kind: ResourceId<'_>,
    id: ResourceId<'_>,
) -> Result<Option<&'a [u8]>, Error> {
    find_display_entry(application, display_driver, kind, id)?
        .map(|entry| entry.data().map_err(|_| Error::InvalidResource))
        .transpose()
}

pub(crate) fn find_display_entry<'a>(
    application: Option<&Resources<'a>>,
    display_driver: Option<&Resources<'a>>,
    kind: ResourceId<'_>,
    id: ResourceId<'_>,
) -> Result<Option<Resource<'a>>, Error> {
    for module in [application, display_driver].into_iter().flatten() {
        if let Some(entry) = module.find_entry(kind, id).map_err(|_| Error::InvalidResource)? {
            return Ok(Some(entry));
        }
    }
    Ok(None)
}

/// Copy a length-prefixed ANSI resource string into a caller buffer.
///
/// The result counts the copied bytes without the terminator. An absent
/// string returns zero and an empty C string when there is room for it.
pub fn load_string(
    resources: &Resources<'_>,
    id: u32,
    output: &mut [u8],
) -> Result<u32, InvalidResource> {
    if output.is_empty() {
        return Ok(0);
    }
    let block = ResourceId::Number(id / 16 + 1);
    let mut string = &[][..];
    if let Some(mut bytes) = resources.find(RT_STRING, block)? {
        for _ in 0..=(id % 16) {
            let (&length, tail) = bytes.split_first().ok_or(InvalidResource)?;
            (string, bytes) = tail
                .split_at_checked(usize::from(length))
                .ok_or(InvalidResource)?;
        }
    }
    Ok(copy_c_string(string, output))
}

pub(crate) fn copy_c_string(string: &[u8], output: &mut [u8]) -> u32 {
    if output.is_empty() {
        return 0;
    }
    let copied = string.len().min(output.len() - 1);
    output[..copied].copy_from_slice(&string[..copied]);
    output[copied] = 0;
    copied as u32
}
