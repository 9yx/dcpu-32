//! The for header and the expanded list of values used by its body.
use super::{
    comment_end,
    conditional::{Keyword, Lists},
    here, skip_layout, valid_name, word_break, Error, Expansion, Here, Lexer, MAX_LINE,
};
#[cfg(any(target_arch = "dcpu32", test))]
use super::{path_arguments, PathLookup, Token, Word};

// The process-entry ABI admits 128 arguments and 4096 bytes of argv/envp.
#[cfg(any(target_arch = "dcpu32", test))]
const ITEM_COUNT: usize = dcpu32_user::wordexp::MAX_WORDS;
#[cfg(any(target_arch = "dcpu32", test))]
const ITEM_BYTES: usize = dcpu32_user::wordexp::MAX_BYTES;

#[cfg_attr(not(any(target_arch = "dcpu32", test)), allow(dead_code))]
pub(in crate::shell) struct ForLoop<'a> {
    pub name: &'a [u8],
    pub words: Option<&'a [u8]>,
    pub body: &'a [u8],
}

impl<'a> ForLoop<'a> {
    pub(super) fn parse(lists: &mut Lists<'a>) -> Result<Self, Error> {
        let line = lists.line;
        let start = skip_layout(line, lists.at, false);
        let name_end = checked_word(line, start, lists.grammar_depth(), lists.here)?;
        let name = &line[start..name_end];
        if !valid_name(name) {
            return Err(Error::Syntax);
        }

        let mut at = here::layout(lists.here, line, name_end)?;
        let words = if let Some((Keyword::In, after)) = Keyword::at(line, at) {
            let (end, next) = checked_list(line, after, lists.grammar_depth(), lists.here)?;
            at = here::layout(lists.here, line, next)?;
            Some(&line[after..end])
        } else {
            if line.get(at) == Some(&b';') {
                // A semicolon may follow the name, but not a preceding line break.
                if at != skip_layout(line, name_end, false) {
                    return Err(Error::Syntax);
                }
                at = here::layout(lists.here, line, at + 1)?;
            }
            None
        };
        lists.at = match Keyword::at(line, at) {
            Some((Keyword::Do, next)) => next,
            _ if at == line.len() => return Err(Error::Incomplete),
            _ => return Err(Error::Syntax),
        };
        let (body, _) = lists.take(&[Keyword::Done])?;
        Ok(Self { name, words, body })
    }
}

#[inline(never)]
fn checked_word(line: &[u8], at: usize, depth: u8, here: Option<Here<'_>>) -> Result<usize, Error> {
    if line.get(at).is_none_or(|&byte| word_break(byte) || byte == b'#') {
        return Err(Error::Syntax);
    }
    let mut output = [0; MAX_LINE];
    let mut expansion = Expansion::syntax_at(depth, here);
    let mut lexer = Lexer::new(line, at, &mut expansion, 0);
    lexer.word(&mut output, None, None)?;
    Ok(lexer.at)
}

fn checked_list(line: &[u8], mut at: usize, depth: u8, here: Option<Here<'_>>) -> Result<(usize, usize), Error> {
    loop {
        at = skip_layout(line, at, false);
        match line.get(at) {
            Some(b'\n') => return Ok((at, here::newline(here, line, at + 1)?)),
            Some(b';') => return Ok((at, at + 1)),
            Some(b'#') => {
                let newline = comment_end(line, at);
                if newline == line.len() {
                    return Err(Error::Incomplete);
                }
                return Ok((at, here::newline(here, line, newline + 1)?));
            }
            None => return Err(Error::Incomplete),
            _ => at = checked_word(line, at, depth, here)?,
        }
    }
}

#[cfg(any(target_arch = "dcpu32", test))]
pub(in crate::shell) struct ForItems {
    text: [u8; ITEM_BYTES],
    fields: [Word; ITEM_COUNT],
    len: usize,
}

#[cfg(any(target_arch = "dcpu32", test))]
impl ForItems {
    pub(in crate::shell) const fn new() -> Self {
        Self { text: [0; ITEM_BYTES], fields: [Word::EMPTY; ITEM_COUNT], len: 0 }
    }

    // Expand before the first iteration so the body can freely replace its
    // own named and positional parameters without changing the stored items.
    #[inline(never)]
    pub(in crate::shell) fn load(
        &mut self, words: Option<&[u8]>, expansion: &mut Expansion<'_>, lookup: Option<PathLookup>,
    ) -> Result<(), Error> {
        self.len = 0;
        if let Some(line) = words {
            let mut quoted = [0; ITEM_BYTES.div_ceil(8)];
            let mut lexer = Lexer::new(line, 0, expansion, 0);
            loop {
                lexer.at = skip_layout(line, lexer.at, false);
                if lexer.at == line.len() {
                    break;
                }
                let start = lexer.at;
                let fields = &mut self.fields[self.len..];
                let bits = lookup.map(|_| quoted.as_mut_slice());
                if let Token::Words(count) = lexer.word(&mut self.text, bits, Some(fields))? {
                    self.len += count;
                }
                if lexer.at == start {
                    return Err(Error::Syntax);
                }
            }
            if let Some(lookup) = lookup {
                if path_arguments::has_patterns(&self.text, &quoted, &self.fields[..self.len]) {
                    self.expand_paths(&quoted, lookup, expansion.collation())?;
                }
            }
        } else {
            let mut used = 0;
            for index in 0..expansion.values.len() {
                let value = expansion.values.get(index).unwrap();
                let end = used + value.len();
                let slot = self.text.get_mut(used..end).ok_or(Error::Limit)?;
                let field = self.fields.get_mut(index).ok_or(Error::Limit)?;
                slot.copy_from_slice(value);
                *field = Word { start: used as u16, end: end as u16 };
                used = end;
                self.len += 1;
            }
        }
        Ok(())
    }

    #[inline(never)]
    fn expand_paths(
        &mut self, quotes: &[u8], lookup: PathLookup, collation: Option<super::pattern::CollationRecord<'static>>,
    ) -> Result<(), Error> {
        let mut text = [0; ITEM_BYTES];
        let mut fields = [Word::EMPTY; ITEM_COUNT];
        let mut output = path_arguments::Output::new(&mut text, &mut fields);
        output.extend(&self.text, quotes, &self.fields[..self.len], lookup, collation)?;
        self.len = output.len();
        self.text = text;
        self.fields = fields;
        Ok(())
    }

    pub(in crate::shell) fn values(&self) -> impl Iterator<Item = &[u8]> + '_ {
        self.fields[..self.len].iter().map(|field| field.get(&self.text))
    }
}
