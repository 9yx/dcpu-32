use crate::{Error, Name, User, WindowHandle};

/// Property slots shared by the windows in one USER instance.
pub const MAX_PROPERTIES: usize = 32;
pub const MAX_PROPERTY_NAME_BYTES: usize = 255;
const MAX_INTEGER_ATOM: u32 = 0xbfff;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PropertyKey<'a> {
    Name(&'a [u8]),
    IntegerAtom(u32),
}

#[derive(Clone, Copy)]
pub(crate) struct Property {
    window: WindowHandle,
    name: Name<MAX_PROPERTY_NAME_BYTES>,
    value: u32,
    serial: u64,
}

impl User {
    /// Associate an application-owned value with a case-insensitive key.
    pub fn set_prop(
        &mut self,
        window: WindowHandle,
        key: PropertyKey<'_>,
        value: u32,
    ) -> Result<(), Error> {
        self.window(window)?;
        let mut name = property_name(key)?;
        for property in self.properties.iter_mut().flatten() {
            if same_name(&property.name, &name) {
                if property.window == window {
                    property.value = value;
                    return Ok(());
                }
                name = property.name;
            }
        }
        let slot = self
            .properties
            .iter_mut()
            .find(|slot| slot.is_none())
            .ok_or(Error::Capacity)?;
        let serial = self.next_property;
        self.next_property = serial.checked_add(1).ok_or(Error::Capacity)?;
        *slot = Some(Property {
            window,
            name,
            value,
            serial,
        });
        Ok(())
    }

    /// `Some(0)` represents a present property whose value is zero.
    pub fn get_prop(
        &self,
        window: WindowHandle,
        key: PropertyKey<'_>,
    ) -> Result<Option<u32>, Error> {
        Ok(self
            .property_index(window, key)?
            .map(|index| self.properties[index].unwrap().value))
    }

    pub fn remove_prop(
        &mut self,
        window: WindowHandle,
        key: PropertyKey<'_>,
    ) -> Result<Option<u32>, Error> {
        Ok(self
            .property_index(window, key)?
            .and_then(|index| self.properties[index].take())
            .map(|property| property.value))
    }

    /// Visit remaining properties in insertion order. The callback may remove
    /// entries or destroy the window. Additions are visible on the next walk.
    /// Return the last callback result, or zero if no property was visited.
    pub fn enum_props(
        &mut self,
        window: WindowHandle,
        mut visit: impl FnMut(&mut Self, WindowHandle, &[u8], u32) -> i32,
    ) -> Result<i32, Error> {
        self.window(window)?;
        let end = self.next_property;
        let mut start = 0;
        let mut result = 0;
        while let Some(property) = self
            .properties
            .iter()
            .flatten()
            .filter(|p| p.window == window && (start..end).contains(&p.serial))
            .min_by_key(|p| p.serial)
            .copied()
        {
            result = visit(self, window, property.name.as_bytes(), property.value);
            if result == 0 {
                break;
            }
            start = property.serial + 1;
        }
        Ok(result)
    }

    pub(crate) fn clear_window_properties(&mut self, window: WindowHandle) {
        for slot in &mut self.properties {
            if slot.is_some_and(|property| property.window == window) {
                *slot = None;
            }
        }
    }

    fn property_index(
        &self,
        window: WindowHandle,
        key: PropertyKey<'_>,
    ) -> Result<Option<usize>, Error> {
        self.window(window)?;
        let name = property_name(key)?;
        Ok(self.properties.iter().position(|slot| {
            slot.as_ref()
                .is_some_and(|p| p.window == window && same_name(&p.name, &name))
        }))
    }
}

fn property_name(key: PropertyKey<'_>) -> Result<Name<MAX_PROPERTY_NAME_BYTES>, Error> {
    let atom = match key {
        PropertyKey::Name(name) => {
            if name.is_empty() || name.len() > MAX_PROPERTY_NAME_BYTES {
                return Err(Error::InvalidParameter);
            }
            match name.strip_prefix(b"#") {
                Some(digits) if digits.iter().all(u8::is_ascii_digit) => digits
                    .iter()
                    .try_fold(0u32, |n, &digit| {
                        n.checked_mul(10)?.checked_add(u32::from(digit - b'0'))
                    })
                    .ok_or(Error::InvalidParameter)?,
                _ => return Name::new(name),
            }
        }
        PropertyKey::IntegerAtom(atom) => atom,
    };
    if !(1..=MAX_INTEGER_ATOM).contains(&atom) {
        return Err(Error::InvalidParameter);
    }
    let mut decimal = [b'#'; 6];
    let mut index = decimal.len();
    let mut digits = atom;
    while digits != 0 {
        index -= 1;
        decimal[index] = b'0' + (digits % 10) as u8;
        digits /= 10;
    }
    Name::new(&decimal[index - 1..])
}

fn same_name(
    left: &Name<MAX_PROPERTY_NAME_BYTES>,
    right: &Name<MAX_PROPERTY_NAME_BYTES>,
) -> bool {
    fn uppercase(byte: u8) -> u8 {
        match byte {
            b'a'..=b'z' | 0xe0..=0xfe => byte - 0x20,
            _ => byte,
        }
    }

    let (left, right) = (left.as_bytes(), right.as_bytes());
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .all(|(&left, &right)| uppercase(left) == uppercase(right))
}
