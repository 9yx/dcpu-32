use dcpu32_programs::split::decimal;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RecordMode {
    Block,
    Unblock,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    Ascii,
    Ebcdic,
    Ibm,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Case {
    Lower,
    Upper,
}

pub struct Skip {
    pub blocks: u64,
    pub offset: i64,
}

pub struct Options<'a> {
    pub input: Option<&'a [u8]>,
    pub output: Option<&'a [u8]>,
    pub ibs: usize,
    pub obs: usize,
    pub cbs: usize,
    pub skip: Skip,
    pub seek: Option<i64>,
    pub count: Option<u64>,
    pub fullblock: bool,
    pub direct: bool,
    pub record: Option<RecordMode>,
    pub encoding: Option<Encoding>,
    pub case: Option<Case>,
    pub swab: bool,
    pub sync: bool,
    pub noerror: bool,
    pub notrunc: bool,
}

impl<'a> Options<'a> {
    pub fn parse(args: impl Iterator<Item = &'a [u8]>) -> Result<Self, &'a [u8]> {
        let mut options = Self {
            input: None, output: None, ibs: 512, obs: 512, cbs: 0,
            skip: Skip { blocks: 0, offset: 0 }, seek: None, count: None, fullblock: false, direct: false,
            record: None, encoding: None, case: None,
            swab: false, sync: false, noerror: false, notrunc: false,
        };
        let mut bs = None;
        let mut skip_blocks = 0;
        let mut seek_blocks = None;
        for arg in args {
            let (key, value) = arg.split_at(arg.iter().position(|&b| b == b'=').ok_or(arg)?);
            let value = &value[1..];
            match key {
                b"if" => options.input = Some(value),
                b"of" => options.output = Some(value),
                b"bs" => bs = Some(size(value).ok_or(arg)?),
                b"ibs" => options.ibs = size(value).ok_or(arg)?,
                b"obs" => options.obs = size(value).ok_or(arg)?,
                b"cbs" => options.cbs = size(value).ok_or(arg)?,
                b"skip" => skip_blocks = blocks(value).ok_or(arg)?,
                b"seek" => seek_blocks = Some(blocks(value).ok_or(arg)?),
                b"count" => options.count = Some(blocks(value).ok_or(arg)?),
                b"iflags" | b"iflag" if value == b"fullblock" => options.fullblock = true,
                b"conv" => {
                    for flag in value.split(|&byte| byte == b',') {
                        let valid = match flag {
                            b"ascii" => choose(&mut options.encoding, Encoding::Ascii),
                            b"ebcdic" => choose(&mut options.encoding, Encoding::Ebcdic),
                            b"ibm" => choose(&mut options.encoding, Encoding::Ibm),
                            b"block" => choose(&mut options.record, RecordMode::Block),
                            b"unblock" => choose(&mut options.record, RecordMode::Unblock),
                            b"lcase" => choose(&mut options.case, Case::Lower),
                            b"ucase" => choose(&mut options.case, Case::Upper),
                            b"swab" => { options.swab = true; true }
                            b"sync" => { options.sync = true; true }
                            b"noerror" => { options.noerror = true; true }
                            b"notrunc" => { options.notrunc = true; true }
                            _ => false,
                        };
                        if !valid {
                            return Err(arg);
                        }
                    }
                }
                _ => return Err(arg),
            }
        }
        if let Some(size) = bs {
            options.ibs = size;
            options.obs = size;
            options.direct = options.case.is_none() && options.record.is_none()
                && options.encoding.is_none() && !options.swab;
        }
        if let Some(encoding) = options.encoding {
            let mode = if encoding == Encoding::Ascii { RecordMode::Unblock } else { RecordMode::Block };
            if !choose(&mut options.record, mode) {
                return Err(b"conv");
            }
        }
        if options.record.is_some() && options.cbs == 0 {
            return Err(b"cbs");
        }
        options.skip = Skip { blocks: skip_blocks, offset: offset(skip_blocks, options.ibs).ok_or(b"skip".as_slice())? };
        options.seek = seek_blocks.map(|blocks| offset(blocks, options.obs).ok_or(b"seek".as_slice())).transpose()?;
        Ok(options)
    }
}

fn offset(blocks: u64, size: usize) -> Option<i64> {
    i64::try_from(blocks.checked_mul(size as u64)?).ok()
}

fn choose<T: Copy + PartialEq>(current: &mut Option<T>, value: T) -> bool {
    if current.is_some_and(|previous| previous != value) {
        return false;
    }
    *current = Some(value);
    true
}

fn size(text: &[u8]) -> Option<usize> {
    let count = product(text)?;
    (count <= isize::MAX as u64).then_some(count as usize)
}

fn blocks(text: &[u8]) -> Option<u64> {
    if !text.is_empty() && text.iter().all(|&b| b == b'0') {
        Some(0)
    } else {
        product(text)
    }
}

fn product(text: &[u8]) -> Option<u64> {
    text.split(|&b| b == b'x').try_fold(1u64, |total, field| {
        let (digits, scale) = if let Some(digits) = field.strip_suffix(b"k") {
            (digits, 1024)
        } else if let Some(digits) = field.strip_suffix(b"b") {
            (digits, 512)
        } else {
            (field, 1)
        };
        total.checked_mul(decimal(digits)?.get())?.checked_mul(scale)
    })
}
