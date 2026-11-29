//! USER's payload formats over resources already loaded by the caller.
pub use dcpu32_ne_resources::{InvalidResource, ResourceId, Resources};

const RT_STRING: ResourceId<'static> = ResourceId::Number(6);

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
