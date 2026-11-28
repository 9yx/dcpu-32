//! GDI device control, the portable abort callback and the CDMAGDA palette.

use super::{get, Gdi};
use crate::metafile::Command as MetafileCommand;
use crate::{ColorRef, DcHandle, DeviceProfile, Error};

pub type AbortProcedure = fn(DcHandle, i32) -> bool;

/// Device control port. Input and output have the layout of the selected escape.
pub type EscapeDriver<'a> =
    dyn FnMut(DcHandle, u32, &[u8], Option<&mut [u8]>) -> Result<i32, Error> + 'a;

const SET_COLOR_TABLE: u32 = 4;
const GET_COLOR_TABLE: u32 = 5;
const QUERY_SUPPORT: u32 = 8;

pub enum EscapeRequest {
    QuerySupport(u32),
    GetColorTable(u32),
    SetColorTable { index: u32, color: ColorRef },
    SetAbortProcedure(Option<AbortProcedure>),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EscapeResult {
    Supported(bool),
    Color(ColorRef),
    Accepted,
    Unsupported,
}

impl Gdi<'_> {
    pub fn escape(&mut self, dc: DcHandle, request: EscapeRequest) -> Result<EscapeResult, Error> {
        let context = get(&self.contexts, dc.0)?;
        if self.metafiles.is_recording(dc) {
            let (code, len, words) = match request {
                EscapeRequest::QuerySupport(query) => (QUERY_SUPPORT, 4, [query, 0]),
                EscapeRequest::GetColorTable(index) => (GET_COLOR_TABLE, 4, [index, 0]),
                EscapeRequest::SetColorTable { index, color } => {
                    (SET_COLOR_TABLE, 8, [index, color.raw()])
                }
                EscapeRequest::SetAbortProcedure(_) => return Err(Error::InvalidParameter),
            };
            let mut input = [0; 8];
            input[..4].copy_from_slice(&words[0].to_le_bytes());
            input[4..].copy_from_slice(&words[1].to_le_bytes());
            self.metafiles
                .record(dc, MetafileCommand::Escape(code, &input[..len]))?;
            return Ok(EscapeResult::Accepted);
        }
        match request {
            EscapeRequest::QuerySupport(_) => {
                // CDMAGDA Control does not implement QUERYESCSUPPORT.
                Ok(EscapeResult::Supported(false))
            }
            EscapeRequest::GetColorTable(index) | EscapeRequest::SetColorTable { index, .. } => {
                // Both requests return the immutable palette entry in CDMAGDA.
                Ok(palette_entry(context.profile, index)
                    .map_or(EscapeResult::Unsupported, EscapeResult::Color))
            }
            EscapeRequest::SetAbortProcedure(procedure) => {
                self.state_mut(dc)?.abort_procedure = procedure;
                Ok(EscapeResult::Accepted)
            }
        }
    }

    /// Call the built-in device control. A zero result denotes an unsupported escape.
    pub fn escape_raw(
        &mut self,
        dc: DcHandle,
        code: u32,
        input: &[u8],
        output: Option<&mut [u8]>,
    ) -> Result<i32, Error> {
        self.escape_control(dc, code, input, output, None)
    }

    /// Call the selected driver's control entry, or append the input to a recording DC.
    pub fn escape_raw_with_driver(
        &mut self,
        dc: DcHandle,
        code: u32,
        input: &[u8],
        output: Option<&mut [u8]>,
        driver: &mut EscapeDriver<'_>,
    ) -> Result<i32, Error> {
        self.escape_control(dc, code, input, output, Some(driver))
    }

    fn escape_control(
        &mut self,
        dc: DcHandle,
        code: u32,
        input: &[u8],
        output: Option<&mut [u8]>,
        driver: Option<&mut EscapeDriver<'_>>,
    ) -> Result<i32, Error> {
        let profile = get(&self.contexts, dc.0)?.profile;
        if self
            .metafiles
            .record(dc, MetafileCommand::Escape(code, input))?
        {
            return Ok(1);
        }
        if let Some(driver) = driver {
            return driver(dc, code, input, output);
        }
        let index = match (code, input.len()) {
            (GET_COLOR_TABLE, 2) | (SET_COLOR_TABLE, 6) => {
                u32::from(u16::from_le_bytes(input[..2].try_into().unwrap()))
            }
            (GET_COLOR_TABLE, 4) | (SET_COLOR_TABLE, 8) => {
                u32::from_le_bytes(input[..4].try_into().unwrap())
            }
            _ => return Ok(0),
        };
        let Some(color) = palette_entry(profile, index) else {
            return Ok(0);
        };
        if let Some(output) = output {
            output
                .get_mut(..4)
                .ok_or(Error::InvalidParameter)?
                .copy_from_slice(&color.raw().to_le_bytes());
        }
        Ok(1)
    }

    /// With no callback the operation may continue. Otherwise return the
    /// callback's decision without changing its caller-supplied status.
    pub fn query_abort(&self, dc: DcHandle, status: i32) -> Result<bool, Error> {
        let context = get(&self.contexts, dc.0)?;
        Ok(context
            .state
            .abort_procedure
            .is_none_or(|procedure| procedure(dc, status)))
    }
}

fn palette_entry(profile: DeviceProfile, index: u32) -> Option<ColorRef> {
    match (profile, index) {
        (DeviceProfile::Hercules, 0) => Some(ColorRef::BLACK),
        (DeviceProfile::Hercules, 1) => Some(ColorRef::WHITE),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cdmagda_color_escapes_are_an_immutable_two_color_palette() {
        let mut gdi = Gdi::new();
        let dc = gdi.create_ic(DeviceProfile::Hercules).unwrap();
        assert_eq!(
            gdi.escape(dc, EscapeRequest::QuerySupport(5)),
            Ok(EscapeResult::Supported(false))
        );
        assert_eq!(
            gdi.escape(dc, EscapeRequest::GetColorTable(0)),
            Ok(EscapeResult::Color(ColorRef::BLACK))
        );
        assert_eq!(
            gdi.escape(
                dc,
                EscapeRequest::SetColorTable {
                    index: 1,
                    color: ColorRef::BLACK
                }
            ),
            Ok(EscapeResult::Color(ColorRef::WHITE))
        );
        assert_eq!(
            gdi.escape(dc, EscapeRequest::GetColorTable(2)),
            Ok(EscapeResult::Unsupported)
        );
        assert_eq!(
            gdi.dm_color_info(dc, ColorRef::rgb(255, 0, 127))
                .unwrap()
                .physical,
            0x00ff_ffff
        );
    }

    #[test]
    fn abort_callback_observes_full_status_and_restores_with_dc() {
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        assert_eq!(gdi.query_abort(dc, i32::MIN), Ok(true));
        let saved = gdi.save_dc(dc).unwrap();
        gdi.escape(
            dc,
            EscapeRequest::SetAbortProcedure(Some(|id, status| id.raw() != 0 && status == 70_000)),
        )
        .unwrap();
        assert_eq!(gdi.query_abort(dc, 70_000), Ok(true));
        assert_eq!(gdi.query_abort(dc, -70_000), Ok(false));
        gdi.restore_dc(dc, saved).unwrap();
        assert_eq!(gdi.query_abort(dc, -70_000), Ok(true));
        gdi.delete_dc(dc).unwrap();
        assert_eq!(gdi.query_abort(dc, 0), Err(Error::InvalidHandle));
    }

    #[test]
    fn raw_hercules_control_accepts_oem_and_native_palette_data() {
        let mut gdi = Gdi::new();
        let dc = gdi.create_ic(DeviceProfile::Hercules).unwrap();
        let mut output = [0xa5; 5];
        assert_eq!(
            gdi.escape_raw(dc, GET_COLOR_TABLE, &[1, 0], Some(&mut output)),
            Ok(1)
        );
        assert_eq!(output, [255, 255, 255, 0, 0xa5]);
        assert_eq!(
            gdi.escape_raw(dc, SET_COLOR_TABLE, &[0; 8], Some(&mut output)),
            Ok(1)
        );
        assert_eq!(output, [0, 0, 0, 0, 0xa5]);
        assert_eq!(
            gdi.escape_raw(dc, GET_COLOR_TABLE, &[2, 0], Some(&mut output)),
            Ok(0)
        );
        assert_eq!(
            gdi.escape_raw(dc, GET_COLOR_TABLE, &[1, 0], Some(&mut output[..3])),
            Err(Error::InvalidParameter)
        );
        assert_eq!(gdi.escape_raw(dc, GET_COLOR_TABLE, &[1, 0], None), Ok(1));
        assert_eq!(output, [0, 0, 0, 0, 0xa5]);
    }
}
