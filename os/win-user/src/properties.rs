use crate::{
    oem_text::{integer_atom_name, parse_oem_integer_atom},
    Error, Name, User, WindowHandle, INTEGER_ATOM_NAME_BYTES,
};

/// Property slots shared by the windows in one USER instance.
pub const MAX_PROPERTIES: usize = 32;
pub const MAX_PROPERTY_NAME_BYTES: usize = 255;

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
        for (index, slot) in self.properties.iter().enumerate() {
            if let Some(property) = slot.filter(|property| same_name(property.name.as_bytes(), name.as_bytes())) {
                if property.window == window {
                    // After fork a new session identity must publish the inherited name.
                    self.property_session(window, name.as_bytes())?;
                    self.properties[index].as_mut().unwrap().value = value;
                    return Ok(());
                }
                name = property.name;
            }
        }
        let slot = self
            .properties
            .iter()
            .position(Option::is_none)
            .ok_or(Error::Capacity)?;
        let serial = self.next_property;
        let next = serial.checked_add(1).ok_or(Error::Capacity)?;
        self.publish_property_atom(window, name.as_bytes(), true)?;
        self.next_property = next;
        self.properties[slot] = Some(Property {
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
        let Some(index) = self.property_index(window, key)? else { return Ok(None) };
        let property = self.properties[index].unwrap();
        self.publish_property_atom(window, property.name.as_bytes(), false)?;
        self.properties[index] = None;
        Ok(Some(property.value))
    }

    fn publish_property_atom(&mut self, window: WindowHandle, name: &[u8], add: bool) -> Result<(), Error> {
        if let Some((session, identity)) = self.property_session(window, name)? {
            (session.update_property_atom)(identity, name, add)?;
        }
        Ok(())
    }

    fn property_session(&mut self, window: WindowHandle, name: &[u8]) -> Result<Option<(crate::WindowSession, crate::SessionWindow)>, Error> {
        let Some(session) = self.window_session else { return Ok(None) };
        if self.window(window)?.destroying || parse_oem_integer_atom(name).is_some() {
            return Ok(None);
        }
        Ok(Some((session, self.session_window(window)?)))
    }

    pub(crate) fn publish_inherited_property_atoms(&self, handle: WindowHandle, identity: crate::SessionWindow) -> Result<(), Error> {
        let Some(session) = self.window_session else { return Ok(()) };
        for property in self.properties.iter().flatten().filter(|property| property.window == handle) {
            let name = property.name.as_bytes();
            if parse_oem_integer_atom(name).is_none() {
                (session.update_property_atom)(identity, name, true)?;
            }
        }
        Ok(())
    }

    /// Visit remaining properties in insertion order. The callback may remove
    /// entries or destroy the window. Additions are visible on the next walk.
    /// Return the last callback result, or zero if no property was visited.
    pub fn enum_props(
        &mut self,
        window: WindowHandle,
        mut visit: impl FnMut(&mut Self, WindowHandle, &[u8], u32) -> i32,
    ) -> Result<i32, Error> {
        self.walk_properties(window, |user, property| {
            Ok(visit(user, window, property.name.as_bytes(), property.value))
        }, true)
    }

    /// Use the stored property names and continue after a zero callback result.
    pub fn enum_props_oem(
        &mut self,
        window: WindowHandle,
        mut visit: impl FnMut(&mut Self, WindowHandle, &[u8], u32) -> i32,
    ) -> Result<i32, Error> {
        self.walk_properties(window, |user, property| {
            Ok(visit(user, window, property.name.as_bytes(), property.value))
        }, false)
    }

    /// CompuData OEM USER.27 looks up the property value as an atom for the callback name.
    pub fn enum_props_compudata(
        &mut self,
        window: WindowHandle,
        mut read_string_atom: impl FnMut(u32, &mut [u8]) -> Result<usize, Error>,
        mut visit: impl FnMut(&mut Self, WindowHandle, &[u8], u32) -> i32,
    ) -> Result<i32, Error> {
        self.walk_properties(window, |user, property| {
            let value = property.value;
            let mut decimal = [0; INTEGER_ATOM_NAME_BYTES];
            let mut string = [0; MAX_PROPERTY_NAME_BYTES];
            let name = match value {
                1..=0xbfff => integer_atom_name(value, &mut decimal)?,
                0xc000..=0xffff => {
                    let count = read_string_atom(value, &mut string)?;
                    string.get(..count).ok_or(Error::InvalidParameter)?
                }
                _ => &[],
            };
            Ok(visit(user, window, name, value))
        }, false)
    }

    fn walk_properties(
        &mut self,
        window: WindowHandle,
        mut visit: impl FnMut(&mut Self, Property) -> Result<i32, Error>,
        stop_on_zero: bool,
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
            result = visit(self, property)?;
            if stop_on_zero && result == 0 {
                break;
            }
            start = property.serial + 1;
        }
        Ok(result)
    }

    /// Whether a live property holds the canonical atom name in this USER instance.
    pub fn has_property_atom(&self, name: &[u8]) -> bool {
        self.properties.iter().flatten().any(|property| same_name(property.name.as_bytes(), name))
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
                .is_some_and(|p| p.window == window && same_name(p.name.as_bytes(), name.as_bytes()))
        }))
    }
}

fn property_name(key: PropertyKey<'_>) -> Result<Name<MAX_PROPERTY_NAME_BYTES>, Error> {
    let atom = match key {
        PropertyKey::Name(name) => {
            if name.is_empty() || name.len() > MAX_PROPERTY_NAME_BYTES {
                return Err(Error::InvalidParameter);
            }
            let Some(atom) = parse_oem_integer_atom(name) else {
                return Name::new(name);
            };
            atom
        }
        PropertyKey::IntegerAtom(atom) => atom,
    };
    let mut decimal = [0; INTEGER_ATOM_NAME_BYTES];
    Name::new(integer_atom_name(atom, &mut decimal)?)
}

fn same_name(left: &[u8], right: &[u8]) -> bool {
    left.len() == right.len() && left.iter().zip(right).all(|(&left, &right)| {
        crate::fold_window_caption_byte(left) == crate::fold_window_caption_byte(right)
    })
}
