//! Byte ranges of text fields as encoded in the input.

pub(crate) fn split<'a, 's>(
    line: &'a [u8], separator: Option<&'s [u8]>,
) -> impl Iterator<Item = &'a [u8]> + use<'a, 's> {
    let mut remaining = Some(line);
    core::iter::from_fn(move || {
        let line = remaining.take()?;
        let next = match separator {
            None => line.iter().position(|&byte| matches!(byte, b' ' | b'\t')),
            Some([]) => None,
            Some([byte]) => line.iter().position(|value| value == byte),
            Some(separator) => line.windows(separator.len()).position(|field| field == separator),
        };
        if let Some(end) = next {
            let width = separator.map_or(1, <[u8]>::len);
            remaining = Some(&line[end + width..]);
            Some(&line[..end])
        } else {
            Some(line)
        }
    })
}
