use crate::{
    resources::{InvalidResource, ResourceId, Resources},
    Rect,
};

const RT_DIALOG: ResourceId<'static> = ResourceId::Number(5);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DialogControlClass<'a> {
    Builtin(u8),
    Named(&'a [u8]),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DialogControl<'a> {
    pub rect: Rect,
    pub id: u32,
    pub style: u32,
    pub class: DialogControlClass<'a>,
    pub title: ResourceId<'a>,
    pub creation_data: &'a [u8],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DialogTemplate<'a> {
    pub style: u32,
    pub rect: Rect,
    pub menu: ResourceId<'a>,
    pub class: &'a [u8],
    pub title: &'a [u8],
    count: u8,
    controls: &'a [u8],
}

pub fn load_dialog_template<'a>(
    resources: &Resources<'a>,
    id: ResourceId<'_>,
) -> Result<Option<DialogTemplate<'a>>, InvalidResource> {
    resources
        .find(RT_DIALOG, id)?
        .map(DialogTemplate::parse)
        .transpose()
}

impl<'a> DialogTemplate<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Self, InvalidResource> {
        let mut input = Input(bytes);
        let style = input.dword()?;
        let count = input.byte()?;
        let rect = input.rect()?;
        let menu = input.identifier()?;
        let class = input.string()?;
        let title = input.string()?;
        let controls = input.0;
        for _ in 0..count {
            input.control()?;
        }
        // The NE directory rounds resource lengths to its allocation unit.
        // Bytes after the declared controls are uninterpreted.
        Ok(Self {
            style,
            rect,
            menu,
            class,
            title,
            count,
            controls,
        })
    }

    pub fn controls(&self) -> impl ExactSizeIterator<Item = DialogControl<'a>> + 'a {
        let mut input = Input(self.controls);
        (0..self.count).map(move |_| input.control().expect("validated dialog controls"))
    }
}

struct Input<'a>(&'a [u8]);

impl<'a> Input<'a> {
    fn take(&mut self, bytes: usize) -> Result<&'a [u8], InvalidResource> {
        let (value, rest) = self.0.split_at_checked(bytes).ok_or(InvalidResource)?;
        self.0 = rest;
        Ok(value)
    }

    fn byte(&mut self) -> Result<u8, InvalidResource> {
        Ok(self.take(1)?[0])
    }

    fn word(&mut self) -> Result<u16, InvalidResource> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }

    fn dword(&mut self) -> Result<u32, InvalidResource> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn rect(&mut self) -> Result<Rect, InvalidResource> {
        let x = i32::from(self.word()? as i16);
        let y = i32::from(self.word()? as i16);
        let width = i32::from(self.word()? as i16);
        let height = i32::from(self.word()? as i16);
        Ok(Rect::new(x, y, x + width, y + height))
    }

    fn string(&mut self) -> Result<&'a [u8], InvalidResource> {
        let length = self
            .0
            .iter()
            .position(|&byte| byte == 0)
            .ok_or(InvalidResource)?;
        Ok(&self.take(length + 1)?[..length])
    }

    fn identifier(&mut self) -> Result<ResourceId<'a>, InvalidResource> {
        if self.0.first() == Some(&0xff) {
            self.byte()?;
            Ok(ResourceId::Number(u32::from(self.word()?)))
        } else {
            Ok(ResourceId::Name(self.string()?))
        }
    }

    fn control(&mut self) -> Result<DialogControl<'a>, InvalidResource> {
        let rect = self.rect()?;
        let id = u32::from(self.word()?);
        let style = self.dword()?;
        let class = if self.0.first().is_some_and(|&byte| byte >= 0x80) {
            DialogControlClass::Builtin(self.byte()?)
        } else {
            DialogControlClass::Named(self.string()?)
        };
        let title = self.identifier()?;
        let length = usize::from(self.byte()?);
        let creation_data = self.take(length)?;
        Ok(DialogControl {
            rect,
            id,
            style,
            class,
            title,
            creation_data,
        })
    }
}
