use super::{
    font_module_count, Fon, FontMetrics, FontType, LogFont, SessionFont, StockFont,
    MAX_SESSION_FONTS,
};
use crate::text::Font;
use crate::{DeviceMetrics, Error, Mapping};

const MAX_RESOURCES: usize = 32;

#[derive(Clone, Copy)]
struct Resource<'a> {
    name: &'a [u8],
    data: ResourceData<'a>,
    loads: u32,
    pins: u32,
}

#[derive(Clone, Copy)]
enum ResourceData<'a> {
    Local {
        bytes: &'a [u8],
        fon: Option<Fon<'a>>,
    },
    Shared {
        id: u32,
        offset: usize,
        length: usize,
        count: usize,
    },
}

impl<'a> Resource<'a> {
    fn parse(name: &'a [u8], bytes: &'a [u8]) -> Result<Self, Error> {
        let fon = if bytes.starts_with(b"MZ") {
            Some(super::validated_font_module(bytes)?)
        } else {
            Font::parse(bytes)?;
            None
        };
        Ok(Self {
            name,
            data: ResourceData::Local { bytes, fon },
            loads: 1,
            pins: 0,
        })
    }

    fn len(&self) -> usize {
        match self.data {
            ResourceData::Local { fon, .. } => fon.map_or(1, |fon| fon.fonts().len()),
            ResourceData::Shared { count, .. } => count,
        }
    }

    fn bytes<'s>(&'s self, storage: &'s [u8]) -> &'s [u8] {
        match self.data {
            ResourceData::Local { bytes, .. } => bytes,
            ResourceData::Shared { offset, length, .. } => &storage[offset..offset + length],
        }
    }

    fn session_id(&self) -> Option<u32> {
        match self.data {
            ResourceData::Shared { id, .. } => Some(id),
            ResourceData::Local { .. } => None,
        }
    }

    fn font<'s>(&'s self, storage: &'s [u8], ordinal: usize) -> Option<Font<'s>> {
        let bytes = self.bytes(storage);
        let fon = match self.data {
            ResourceData::Local { fon, .. } => fon,
            ResourceData::Shared { .. } => Some(Fon::parse(bytes).ok()?),
        };
        let bytes = if let Some(fon) = fon {
            fon.fonts().nth(ordinal)?.data
        } else if ordinal == 0 {
            bytes
        } else {
            return None;
        };
        Font::parse(bytes).ok()
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) struct FaceKey {
    slot: u8,
    ordinal: u16,
}

impl FaceKey {
    pub(crate) const fn resource_bit(self) -> u32 {
        1 << self.slot
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Scale {
    numerator: u32,
    denominator: u32,
}

impl Scale {
    pub(crate) const IDENTITY: Self = Self {
        numerator: 1,
        denominator: 1,
    };

    fn new(scaled: u32, source: u32) -> Self {
        if source == 0 {
            Self::IDENTITY
        } else {
            Self {
                numerator: scaled,
                denominator: source,
            }
        }
    }

    pub(crate) fn metric(self, value: u32) -> Result<u32, Error> {
        rounded(value, self.numerator, self.denominator)
    }

    pub(crate) fn coordinate(self, value: i32) -> Result<i32, Error> {
        let magnitude = i64::from(self.metric(value.unsigned_abs())?);
        i32::try_from(if value < 0 { -magnitude } else { magnitude }).map_err(|_| Error::Overflow)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Realization {
    pub(crate) face: FaceKey,
    pub(crate) horizontal: Scale,
    pub(crate) vertical: Scale,
    pub(crate) escapement: i32,
    pub(crate) orientation: i32,
    pub(crate) style: Synthesized,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Synthesized {
    pub(crate) italic: bool,
    pub(crate) underline: bool,
    pub(crate) strike_out: bool,
    pub(crate) bold: bool,
}

pub(crate) struct FontCatalog<'a> {
    resources: [Option<Resource<'a>>; MAX_RESOURCES],
    hercules_fonts: Option<[FaceKey; 2]>,
    stock_pins: [u32; 5],
    shared: Option<&'a mut [u8]>,
}

impl<'a> FontCatalog<'a> {
    pub(crate) const fn new() -> Self {
        Self {
            resources: [None; MAX_RESOURCES],
            hercules_fonts: None,
            stock_pins: [0; 5],
            shared: None,
        }
    }

    pub(crate) fn install_hercules_fonts(&mut self, bytes: &'a [u8]) -> Result<(), Error> {
        let name = b"HIFONTS.FON";
        if let Some([_, system]) = self.hercules_fonts {
            return if self.resources[usize::from(system.slot)]
                .is_some_and(|resource| resource.bytes(&[]) == bytes)
            {
                Ok(())
            } else {
                Err(Error::InUse)
            };
        }
        let fon = Fon::parse(bytes).map_err(|_| Error::InvalidParameter)?;
        let mut faces = [None; 2];
        for (ordinal, resource) in fon.fonts().enumerate() {
            let stock = match resource.id {
                Some(30) => StockFont::OemFixed,
                Some(28) => StockFont::System,
                _ => continue,
            };
            let font = Font::parse(resource.data)?;
            let log = stock.request();
            let metrics = font.metrics();
            if font.kind() != FontType::Raster
                || font.face() != log.face_name()
                || metrics.height != log.height as u32
                || metrics.average_width != log.width as u32
                || metrics.charset != log.charset
                || metrics.pitch_and_family & 1 != 0
            {
                return Err(Error::InvalidParameter);
            }
            let index = usize::from(stock == StockFont::System);
            if faces[index].replace(ordinal as u16).is_some() {
                return Err(Error::InvalidParameter);
            }
        }
        let [Some(oem), Some(system)] = faces else {
            return Err(Error::InvalidParameter);
        };
        self.add(name, bytes)?;
        let slot = self
            .resources
            .iter()
            .position(|slot| {
                slot.is_some_and(|resource| resource.loads != 0 && same_face(resource.name, name))
            })
            .unwrap() as u8;
        self.hercules_fonts = Some([
            FaceKey { slot, ordinal: oem },
            FaceKey {
                slot,
                ordinal: system,
            },
        ]);
        Ok(())
    }

    pub(crate) fn has_system_font(&self) -> bool {
        self.hercules_fonts.is_some()
    }

    pub(crate) fn realize_stock(
        &self,
        stock: StockFont,
        mapping: Mapping,
        device: Option<DeviceMetrics>,
    ) -> Result<Realization, Error> {
        let bound = match (self.hercules_fonts, stock) {
            (Some([oem, _]), StockFont::OemFixed) => Some(oem),
            (Some([_, system]), StockFont::System) => Some(system),
            _ => None,
        };
        self.choose_font(
            &stock.request(),
            self.stock_pins[stock.offset()],
            mapping,
            device,
            true,
            bound,
        )
    }

    pub(crate) fn select_stock(
        &mut self,
        stock: StockFont,
        mapping: Mapping,
        device: Option<DeviceMetrics>,
    ) -> Result<Realization, Error> {
        let realization = self.realize_stock(stock, mapping, device)?;
        let bit = realization.face.resource_bit();
        if self.stock_pins[stock.offset()] & bit == 0 {
            self.pin(realization.face);
            self.stock_pins[stock.offset()] |= bit;
        }
        Ok(realization)
    }

    pub(crate) fn add(&mut self, name: &'a [u8], bytes: &'a [u8]) -> Result<u32, Error> {
        if name.is_empty() || name.contains(&0) {
            return Err(Error::InvalidParameter);
        }
        if let Some(resource) = self.resources.iter_mut().flatten().find(|resource| {
            same_face(resource.name, name) && (resource.loads > 0 || resource.bytes(&[]) == bytes)
        }) {
            if resource.bytes(&[]) != bytes {
                return Err(Error::InvalidParameter);
            }
            resource.loads = resource.loads.checked_add(1).ok_or(Error::Overflow)?;
            return Ok(resource.len() as u32);
        }
        let resource = Resource::parse(name, bytes)?;
        let count = resource.len() as u32;
        if count == 0 {
            return Ok(0);
        }
        let slot = self
            .resources
            .iter_mut()
            .find(|slot| slot.is_none())
            .ok_or(Error::Capacity)?;
        *slot = Some(resource);
        Ok(count)
    }

    pub(crate) fn remove(&mut self, name: &[u8]) -> bool {
        let stock_slot = self
            .hercules_fonts
            .map(|[_, system]| usize::from(system.slot));
        let Some((_, slot)) = self.resources.iter_mut().enumerate().find(|(index, slot)| {
            let minimum_loads = u32::from(stock_slot == Some(*index));
            slot.is_some_and(|resource| {
                resource.loads > minimum_loads && same_face(resource.name, name)
            })
        }) else {
            return false;
        };
        let resource = slot.as_mut().unwrap();
        resource.loads -= 1;
        if resource.loads == 0 && resource.pins == 0 {
            *slot = None;
        }
        true
    }

    pub(crate) fn contains_session_font(&self, id: u32) -> bool {
        self.resources
            .iter()
            .flatten()
            .any(|resource| resource.session_id() == Some(id))
    }

    pub(crate) fn set_session_font_storage(&mut self, storage: &'a mut [u8]) -> Result<(), Error> {
        if self
            .resources
            .iter()
            .flatten()
            .any(|resource| resource.session_id().is_some())
        {
            return Err(Error::InUse);
        }
        self.shared = Some(storage);
        Ok(())
    }

    pub(crate) fn replace_session_fonts(
        &mut self,
        snapshot: &[SessionFont<'_>],
    ) -> Result<(), Error> {
        if snapshot.len() > MAX_SESSION_FONTS {
            return Err(Error::Capacity);
        }
        let mut pending = [None; MAX_SESSION_FONTS];
        let mut previous = 0;
        for (entry, slot) in snapshot.iter().zip(&mut pending) {
            let id = entry.id();
            if id <= previous {
                return Err(Error::InvalidParameter);
            }
            previous = id;
            let cached = self
                .resources
                .iter()
                .flatten()
                .find(|resource| resource.session_id() == Some(id));
            match (*entry, cached) {
                (SessionFont::Cached(_), Some(_)) => (),
                (SessionFont::Module { bytes, .. }, Some(resource))
                    if resource.bytes(self.shared.as_deref().unwrap_or_default()) == bytes =>
                {
                    ()
                }
                (SessionFont::Module { bytes, .. }, None) => {
                    let count = font_module_count(bytes)? as usize;
                    if count == 0 {
                        return Err(Error::InvalidParameter);
                    }
                    *slot = Some((id, bytes, count));
                }
                _ => return Err(Error::InvalidParameter),
            }
        }
        let includes = |id| {
            snapshot
                .binary_search_by_key(&id, |entry| entry.id())
                .is_ok()
        };
        let mut retained = 0;
        let mut required = 0usize;
        for resource in self.resources.iter().flatten() {
            match resource.data {
                ResourceData::Local { .. } => retained += 1,
                ResourceData::Shared { id, length, .. } if resource.pins != 0 || includes(id) => {
                    retained += 1;
                    required += length;
                }
                _ => (),
            }
        }
        for (_, bytes, _) in pending.iter().flatten() {
            required = required.checked_add(bytes.len()).ok_or(Error::Capacity)?;
        }
        if retained + pending.iter().flatten().count() > self.resources.len() {
            return Err(Error::Capacity);
        }
        let storage = self.shared.as_deref_mut().unwrap_or_default();
        if required > storage.len() {
            return Err(Error::Capacity);
        }
        let mut ordered = [(0, 0); MAX_RESOURCES];
        let mut count = 0;
        for (index, slot) in self.resources.iter_mut().enumerate() {
            let Some(resource) = slot.as_mut() else {
                continue;
            };
            let ResourceData::Shared { id, offset, .. } = resource.data else {
                continue;
            };
            resource.loads = u32::from(includes(id));
            if resource.loads == 0 && resource.pins == 0 {
                *slot = None;
            } else {
                ordered[count] = (offset, index);
                count += 1;
            }
        }
        // Compact in source order. Moving a module never changes the font slot
        // pinned by a realized logical font.
        let mut used = 0;
        ordered[..count].sort_unstable();
        for (start, slot) in ordered[..count].iter().copied() {
            let ResourceData::Shared { offset, length, .. } =
                &mut self.resources[slot].as_mut().unwrap().data
            else {
                unreachable!()
            };
            if start != used {
                storage.copy_within(start..start + *length, used);
            }
            *offset = used;
            used += *length;
        }
        for (slot, (id, bytes, count)) in self
            .resources
            .iter_mut()
            .filter(|slot| slot.is_none())
            .zip(pending.into_iter().flatten())
        {
            let length = bytes.len();
            storage[used..used + length].copy_from_slice(bytes);
            *slot = Some(Resource {
                name: b"",
                data: ResourceData::Shared {
                    id,
                    offset: used,
                    length,
                    count,
                },
                loads: 1,
                pins: 0,
            });
            used += length;
        }
        Ok(())
    }

    pub(crate) fn pin(&mut self, face: FaceKey) {
        // At most one pin per logical font object for each resource. The
        // number of logical objects is bounded by the GDI handle table.
        self.resources[usize::from(face.slot)]
            .as_mut()
            .unwrap()
            .pins += 1;
    }

    pub(crate) fn release(&mut self, mask: u32) {
        for (index, slot) in self.resources.iter_mut().enumerate() {
            if mask & (1 << index) == 0 {
                continue;
            }
            let resource = slot.as_mut().unwrap();
            resource.pins -= 1;
            if resource.loads == 0 && resource.pins == 0 {
                *slot = None;
            }
        }
    }

    pub(crate) fn font(&self, face: FaceKey) -> Result<Font<'_>, Error> {
        self.resources[usize::from(face.slot)]
            .as_ref()
            .and_then(|resource| {
                resource.font(
                    self.shared.as_deref().unwrap_or_default(),
                    usize::from(face.ordinal),
                )
            })
            .ok_or(Error::InvalidHandle)
    }

    fn available_faces(
        &self,
        pins: u32,
        bound: Option<FaceKey>,
    ) -> impl Iterator<Item = (FaceKey, Font<'_>)> + '_ {
        let storage = self.shared.as_deref().unwrap_or_default();
        self.resources
            .iter()
            .enumerate()
            .filter_map(move |(slot, resource)| {
                let resource = resource
                    .as_ref()
                    .filter(|resource| resource.loads > 0 || pins & (1 << slot) != 0)?;
                Some((slot, resource))
            })
            .flat_map(move |(slot, resource)| {
                (0..resource.len()).filter_map(move |ordinal| {
                    let key = FaceKey {
                        slot: slot as u8,
                        ordinal: ordinal as u16,
                    };
                    if bound.is_some_and(|bound| bound != key) {
                        return None;
                    }
                    Some((key, resource.font(storage, ordinal)?))
                })
            })
    }

    pub(crate) fn enumerate(
        &self,
        face_name: Option<&[u8]>,
        mut callback: impl FnMut(LogFont, FontMetrics, FontType) -> i32,
    ) -> i32 {
        let mut last = 0;
        for (key, font) in self.available_faces(0, None) {
            if let Some(name) = face_name {
                if !same_face(name, font.face()) {
                    continue;
                }
            } else if self
                .available_faces(0, None)
                .take_while(|(previous, _)| *previous != key)
                .any(|(_, previous)| same_face(previous.face(), font.face()))
            {
                continue;
            }
            let metrics = font.metrics();
            last = callback(
                LogFont::from_physical(font.face(), metrics),
                metrics,
                font.kind(),
            );
            if last == 0 {
                break;
            }
        }
        last
    }

    pub(crate) fn choose(
        &self,
        request: &LogFont,
        pins: u32,
        mapping: Mapping,
        device: Option<DeviceMetrics>,
    ) -> Result<Realization, Error> {
        self.choose_font(request, pins, mapping, device, false, None)
    }

    fn choose_font(
        &self,
        request: &LogFont,
        pins: u32,
        mapping: Mapping,
        device: Option<DeviceMetrics>,
        device_request: bool,
        bound: Option<FaceKey>,
    ) -> Result<Realization, Error> {
        let window = mapping.window_extent();
        let viewport = mapping.viewport_extent();
        let to_device = |length: i32, w: i32, v: i32| {
            if device_request {
                return Ok(length.unsigned_abs());
            }
            rounded(length.unsigned_abs(), v.unsigned_abs(), w.unsigned_abs())
                .map(|value| value.max(u32::from(length != 0)))
        };
        let target_height = to_device(request.height, window.y, viewport.y)?;
        let target_width = to_device(request.width, window.x, viewport.x)?;
        let mut best = None;
        let mut selected = None;
        for (face, font) in self.available_faces(pins, bound) {
            let metrics = font.metrics();
            let height = if request.height < 0 {
                metrics
                    .height
                    .saturating_sub(metrics.internal_leading)
                    .max(1)
            } else {
                metrics.height
            };
            let allow_scale = request.quality != LogFont::PROOF_QUALITY;
            let is_raster = font.kind() == FontType::Raster;
            let candidate_height =
                scale_for_request(height, target_height, is_raster, allow_scale, 8);
            let width = metrics.average_width.max(1);
            let candidate_width = scale_for_request(width, target_width, is_raster, allow_scale, 5);
            let size_rank = if target_height == 0 {
                (false, 0)
            } else {
                (
                    candidate_height > target_height,
                    candidate_height.abs_diff(target_height),
                )
            };
            let width_rank = if target_width == 0 {
                device.map_or(0, |device| aspect_difference(device, metrics))
            } else {
                u128::from(candidate_width.abs_diff(target_width))
            };
            let desired_pitch = request.pitch_and_family & 3;
            let actual_pitch = if metrics.pitch_and_family & 1 == 0 {
                1
            } else {
                2
            };
            let family = request.pitch_and_family & 0xf0;
            let rank = (
                !request.face_name().is_empty() && !same_face(request.face_name(), font.face()),
                request.charset != metrics.charset,
                request.output_precision == LogFont::OUT_STROKE_PRECIS && is_raster,
                desired_pitch != 0 && desired_pitch != actual_pitch,
                family != 0 && family != metrics.pitch_and_family & 0xf0,
                size_rank,
                width_rank,
                (request.italic != 0) != metrics.italic,
                request.weight != 0 && request.weight.abs_diff(metrics.weight) > 100,
                if request.weight == 0 {
                    0
                } else {
                    request.weight.abs_diff(metrics.weight)
                },
            );
            if best.as_ref().is_none_or(|previous| rank < *previous) {
                selected = Some((
                    face,
                    metrics,
                    height,
                    candidate_height,
                    width,
                    candidate_width,
                ));
                best = Some(rank);
            }
        }
        let (face, metrics, height, candidate_height, width, candidate_width) =
            selected.ok_or(Error::InvalidParameter)?;
        let cell_height = rounded(metrics.height, candidate_height, height)?;
        let logical_height = rounded(
            cell_height,
            window.y.unsigned_abs(),
            viewport.y.unsigned_abs(),
        )?
        .max(1);
        let logical_width = rounded(
            candidate_width,
            window.x.unsigned_abs(),
            viewport.x.unsigned_abs(),
        )?
        .max(1);
        Ok(Realization {
            face,
            horizontal: Scale::new(logical_width, width),
            vertical: Scale::new(logical_height, metrics.height),
            escapement: request.escapement,
            orientation: request.orientation,
            style: Synthesized {
                italic: request.italic != 0 && !metrics.italic,
                underline: request.underline != 0 && !metrics.underlined,
                strike_out: request.strike_out != 0 && !metrics.strike_out,
                bold: request.weight >= 700 && metrics.weight < 700,
            },
        })
    }
}

fn same_face(left: &[u8], right: &[u8]) -> bool {
    left.eq_ignore_ascii_case(right)
}

fn scale_for_request(native: u32, desired: u32, raster: bool, allow: bool, maximum: u32) -> u32 {
    if !allow || desired == 0 {
        native
    } else if raster {
        native * (desired / native).clamp(1, maximum)
    } else {
        desired
    }
}

fn rounded(value: u32, numerator: u32, denominator: u32) -> Result<u32, Error> {
    let denominator = u64::from(denominator);
    let product = u64::from(value) * u64::from(numerator);
    u32::try_from((product + denominator / 2) / denominator).map_err(|_| Error::Overflow)
}

fn aspect_difference(device: DeviceMetrics, font: FontMetrics) -> u128 {
    let px = device.pixels();
    let mm = device.millimeters();
    // Rank the absolute ratio difference using the same fixed denominator
    // for the device and enough fixed-point precision for 16-bit FNT DPI.
    let font_aspect =
        (u128::from(font.horizontal_dpi) << 32) / u128::from(font.vertical_dpi.max(1));
    let device_aspect = ((px.x as u128 * mm.y as u128) << 32) / (px.y as u128 * mm.x as u128);
    font_aspect.abs_diff(device_aspect)
}
