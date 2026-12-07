//! CPU options end at the command name. Its remaining arguments pass through verbatim.
pub(super) struct Options<'a> {
    pub symbols: alloc::vec::Vec<&'a [u8]>,
    pub cpu: bool,
    pub follow: bool,
    pub timing: bool,
    pub stack_words: u32,
    pub interval_us: u64,
    pub duration_us: Option<u64>,
}

pub(super) enum Target<'a> {
    Command(&'a [u8]),
    Process(u32),
}

fn positive(word: &[u8]) -> Option<u32> {
    if word.is_empty() || !word.iter().all(u8::is_ascii_digit) { return None; }
    core::str::from_utf8(word).ok()?.parse().ok().filter(|n| *n != 0)
}

impl<'a> Options<'a> {
    pub fn parse(args: &mut impl Iterator<Item = &'a [u8]>) -> Option<(Self, Target<'a>)> {
        let mut options = Self { symbols: alloc::vec::Vec::new(), cpu: false, follow: false, timing: false, stack_words: 0, interval_us: 1_000_000, duration_us: None };
        let mut pid = None;
        let first = args.next()?;
        if first != b"--cpu" && first != b"-p" {
            return Some((options, Target::Command(if first == b"--" { args.next()? } else { first })));
        }
        options.cpu = true;
        let mut word = if first == b"-p" { Some(first) } else { args.next() };
        while let Some(value) = word {
            match value {
                b"--follow" => options.follow = true,
                b"--symbols" => options.symbols.push(args.next()?),
                b"--timing" => options.timing = true,
                b"--stack-bytes" => {
                    let bytes = positive(args.next()?)?;
                    if bytes > 2048 || bytes % 4 != 0 { return None; }
                    options.stack_words = bytes / 4;
                }
                b"-p" if pid.is_none() => pid = Some(positive(args.next()?)?),
                b"--interval" => options.interval_us = u64::from(positive(args.next()?)?) * 1000,
                b"--duration" => options.duration_us = Some(u64::from(positive(args.next()?)?) * 1000),
                b"--" if pid.is_none() => return Some((options, Target::Command(args.next()?))),
                arg if !arg.starts_with(b"-") && pid.is_none() => return Some((options, Target::Command(arg))),
                _ => return None,
            }
            word = args.next();
        }
        let pid = pid?;
        Some((options, Target::Process(pid)))
    }
}
