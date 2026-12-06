const RT_ACCELTABLE: u16 = 8;

/// A checked OS/2 ACCELTABLE record with little-endian fields.
pub struct AccelTable<'a>(&'a [u8]);

impl<'a> AccelTable<'a> {
    pub fn byte_len(count: u16) -> Option<usize> {
        u16::try_from(4 + usize::from(count) * 6).ok().map(usize::from)
    }

    pub fn parse(bytes: &'a [u8]) -> Option<Self> {
        let count = u16::from_le_bytes(*bytes.first_chunk::<2>()?);
        Some(Self(bytes.get(..Self::byte_len(count)?)?))
    }

    pub fn from_module(file: &'a [u8], id: u16) -> Option<Self> {
        Self::parse(dcpu32_ne_resources::os2::resource(file, RT_ACCELTABLE, id).ok()??)
    }

    pub fn bytes(&self) -> &'a [u8] {
        self.0
    }
}
