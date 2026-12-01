//! Display names for the public process wait categories.
use dcpu32_user::process::WaitChannel;

pub const MAX_BYTES: usize = 1024;

const DEFAULTS: [&[u8]; WaitChannel::Word as usize + 1] = [
    b"", b"ipc", b"deferred", b"uart", b"child", b"timer", b"signal", b"stop", b"word",
];

pub struct Namelist<'a>([&'a [u8]; DEFAULTS.len()]);

impl<'a> Namelist<'a> {
    pub const DEFAULT: Self = Self(DEFAULTS);

    pub fn parse(input: &'a [u8]) -> Option<Self> {
        let mut result = Self::DEFAULT;
        let mut seen = [false; DEFAULTS.len()];
        for row in input.split(|&byte| byte == b'\n') {
            let row = row.split(|&byte| byte == b'#').next().unwrap();
            let mut columns = row.split(|byte| byte.is_ascii_whitespace()).filter(|word| !word.is_empty());
            let Some(category) = columns.next() else { continue };
            let label = columns.next()?;
            let slot = DEFAULTS.iter().position(|&known| known == category)?;
            if seen[slot] || columns.next().is_some()
                || !label.iter().all(|&byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte))
            {
                return None;
            }
            result.0[slot] = label;
            seen[slot] = true;
        }
        Some(result)
    }

    pub fn label(&self, channel: WaitChannel) -> &[u8] {
        self.0[channel as usize]
    }

    pub fn width(&self) -> usize {
        self.0.iter().map(|name| name.len()).max().unwrap_or(0)
    }
}
