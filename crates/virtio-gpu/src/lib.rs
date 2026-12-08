//! VirtIO-GPU 2D resource and scanout model. All wire values are little-endian.
#![forbid(unsafe_code)]

mod cursor;
mod overlay;
mod resource;

use cursor::Cursor;
use overlay::{Overlay, PLANES};
use resource::Resource;
use std::collections::BTreeMap;

pub const WIDTH: u32 = 2560;
pub const HEIGHT: u32 = 1440;
/// DCPU-32 extension. Commands for independently composited overlay planes.
pub const OVERLAY_FEATURE: u64 = 1 << 23;
pub const MOVE_OVERLAY_FEATURE: u64 = 1 << 22;
const SET_OVERLAY: u32 = 0x5000;
const MOVE_OVERLAY: u32 = 0x5001;
const SCREEN: Rect = Rect {
    x: 0,
    y: 0,
    width: WIDTH,
    height: HEIGHT,
};
const RESOURCE_BYTES: usize = 64 << 20;
const OK: u32 = 0x1100;
const DISPLAY_INFO: u32 = 0x1101;
const UNSPEC: u32 = 0x1200;
const OUT_OF_MEMORY: u32 = 0x1201;
const INVALID_SCANOUT: u32 = 0x1202;
const INVALID_RESOURCE: u32 = 0x1203;
const INVALID_PARAMETER: u32 = 0x1205;
type Reply<T> = Result<T, u32>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Rect {
    fn read(data: &[u8], at: usize) -> Reply<Self> {
        Ok(Self {
            x: word(data, at)?,
            y: word(data, at + 4)?,
            width: word(data, at + 8)?,
            height: word(data, at + 12)?,
        })
    }

    fn fits(self, width: u32, height: u32) -> bool {
        self.width != 0
            && self.height != 0
            && self
                .x
                .checked_add(self.width)
                .is_some_and(|end| end <= width)
            && self
                .y
                .checked_add(self.height)
                .is_some_and(|end| end <= height)
    }

    // Only validated or clipped rectangles reach these geometry operations.
    fn intersect(self, other: Self) -> Option<Self> {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        let right = (self.x + self.width).min(other.x + other.width);
        let bottom = (self.y + self.height).min(other.y + other.height);
        (x < right && y < bottom).then(|| Self {
            x,
            y,
            width: right - x,
            height: bottom - y,
        })
    }

    fn union(self, other: Self) -> Self {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        Self {
            x,
            y,
            width: (self.x + self.width).max(other.x + other.width) - x,
            height: (self.y + self.height).max(other.y + other.height) - y,
        }
    }
}

fn word(data: &[u8], at: usize) -> Reply<u32> {
    let bytes = data.get(at..at + 4).ok_or(INVALID_PARAMETER)?;
    Ok(u32::from_le_bytes(bytes.try_into().unwrap()))
}

fn double_word(data: &[u8], at: usize) -> Reply<u64> {
    let bytes = data.get(at..at + 8).ok_or(INVALID_PARAMETER)?;
    Ok(u64::from_le_bytes(bytes.try_into().unwrap()))
}

fn pixel_offset(x: u32, y: u32, stride_pixels: u32) -> usize {
    (y as usize * stride_pixels as usize + x as usize) * 4
}

pub struct Gpu {
    resources: BTreeMap<u32, Resource>,
    scanout: Option<(u32, Rect)>,
    screen: Vec<u8>,
    damage: Option<Rect>,
    cursor: Cursor,
    overlays: [Option<Overlay>; PLANES],
    primary: Option<Vec<u8>>,
}

impl Default for Gpu {
    fn default() -> Self {
        Self {
            resources: BTreeMap::new(),
            scanout: None,
            screen: vec![0; WIDTH as usize * HEIGHT as usize * 4],
            damage: Some(SCREEN),
            cursor: Cursor::default(),
            overlays: Default::default(),
            primary: None,
        }
    }
}

impl Gpu {
    /// Fixed-size scanout, byte order B,G,R,X. Includes the independent cursor plane.
    pub fn screen(&self) -> &[u8] {
        &self.screen
    }

    pub fn scanout_size(&self) -> Option<(u32, u32)> {
        self.scanout.map(|(_, source)| (source.width, source.height))
    }

    pub fn take_damage(&mut self) -> Option<Rect> {
        self.damage.take()
    }

    fn dirty(&mut self, r: Rect) {
        self.damage = Some(self.damage.map_or(r, |old| old.union(r)));
    }

    pub fn command(
        &mut self,
        queue: usize,
        request: &[u8],
        ram: &[u8],
        dma_start: usize,
    ) -> Vec<u8> {
        self.command_negotiated(queue, request, ram, dma_start, 0)
    }

    pub fn command_negotiated(
        &mut self,
        queue: usize,
        request: &[u8],
        ram: &[u8],
        dma_start: usize,
        features: u64,
    ) -> Vec<u8> {
        if queue == 1 {
            let _ = self.cursor_command(request);
            return Vec::new();
        }
        let status = self
            .control(request, ram, dma_start, features)
            .unwrap_or_else(|error| error);
        let mut response = vec![
            0;
            if status == DISPLAY_INFO {
                24 + 16 * 24
            } else {
                24
            }
        ];
        response[..4].copy_from_slice(&status.to_le_bytes());
        if request.len() >= 24 && word(request, 4).unwrap() & 1 != 0 {
            response[4] = 1;
            response[8..20].copy_from_slice(&request[8..20]);
        }
        if status == DISPLAY_INFO {
            response[32..36].copy_from_slice(&WIDTH.to_le_bytes());
            response[36..40].copy_from_slice(&HEIGHT.to_le_bytes());
            response[40] = 1;
        }
        response
    }

    fn control(&mut self, req: &[u8], ram: &[u8], dma_start: usize, features: u64) -> Reply<u32> {
        req.get(..24).ok_or(INVALID_PARAMETER)?;
        match word(req, 0)? {
            0x0100 => return Ok(DISPLAY_INFO),
            0x0101 => {
                let id = word(req, 24)?;
                if id == 0 || self.resources.contains_key(&id) {
                    return Err(INVALID_RESOURCE);
                }
                let allocated: usize = self.resources.values().map(|r| r.pixels.len()).sum();
                if self.resources.len() >= 256 {
                    return Err(OUT_OF_MEMORY);
                }
                let resource = Resource::new(
                    word(req, 28)?,
                    word(req, 32)?,
                    word(req, 36)?,
                    RESOURCE_BYTES - allocated,
                )?;
                self.resources.insert(id, resource);
            }
            0x0102 => {
                req.get(..32).ok_or(INVALID_PARAMETER)?;
                let id = word(req, 24)?;
                self.resources.remove(&id).ok_or(INVALID_RESOURCE)?;
                if self.scanout.is_some_and(|(active, _)| active == id) {
                    self.set_scanout(None);
                }
            }
            0x0103 => {
                let r = Rect::read(req, 24)?;
                if word(req, 40)? != 0 {
                    return Err(INVALID_SCANOUT);
                }
                let id = word(req, 44)?;
                if id == 0 {
                    self.set_scanout(None);
                } else {
                    let resource = self.resources.get(&id).ok_or(INVALID_RESOURCE)?;
                    if !r.fits(resource.width, resource.height)
                        || r.width > WIDTH
                        || r.height > HEIGHT
                    {
                        return Err(INVALID_PARAMETER);
                    }
                    self.set_scanout(Some((id, r)));
                }
            }
            0x0104 => {
                req.get(..48).ok_or(INVALID_PARAMETER)?;
                let r = Rect::read(req, 24)?;
                let id = word(req, 40)?;
                let resource = self.resources.get(&id).ok_or(INVALID_RESOURCE)?;
                if !r.fits(resource.width, resource.height) {
                    return Err(INVALID_PARAMETER);
                }
                if let Some((active, source)) = self.scanout {
                    if active == id {
                        if let Some(area) = source.intersect(r) {
                            self.present(id, source, area);
                        }
                    }
                }
            }
            0x0105 => {
                req.get(..56).ok_or(INVALID_PARAMETER)?;
                let r = Rect::read(req, 24)?;
                let offset = double_word(req, 40)?;
                self.resources
                    .get_mut(&word(req, 48)?)
                    .ok_or(INVALID_RESOURCE)?
                    .transfer(r, offset, ram, dma_start)?;
            }
            0x0106 => self
                .resources
                .get_mut(&word(req, 24)?)
                .ok_or(INVALID_RESOURCE)?
                .attach(req, dma_start, ram.len())?,
            0x0107 => {
                req.get(..32).ok_or(INVALID_PARAMETER)?;
                self.resources
                    .get_mut(&word(req, 24)?)
                    .ok_or(INVALID_RESOURCE)?
                    .detach()?;
            }
            SET_OVERLAY if features & OVERLAY_FEATURE != 0 => self.set_overlay(req)?,
            MOVE_OVERLAY if features & (OVERLAY_FEATURE | MOVE_OVERLAY_FEATURE)
                == (OVERLAY_FEATURE | MOVE_OVERLAY_FEATURE) => self.move_overlay(req)?,
            _ => return Err(UNSPEC),
        }
        Ok(OK)
    }

    fn set_scanout(&mut self, next: Option<(u32, Rect)>) {
        self.cursor.restore(&mut self.screen);
        self.scanout = next;
        self.cursor.viewport = next.map_or((0, 0), |(_, r)| (r.width, r.height));
        self.screen.fill(0);
        if next.is_none() {
            self.overlays = Default::default();
            self.primary = None;
        } else if let Some(primary) = &mut self.primary {
            primary.fill(0);
        }
        self.dirty(SCREEN);
        if let Some((id, source)) = next {
            self.present(id, source, source);
        }
    }

    fn present(&mut self, id: u32, source: Rect, area: Rect) {
        let dest = Rect {
            x: area.x - source.x,
            y: area.y - source.y,
            ..area
        };
        let cursor_overlap = self
            .cursor
            .bounds()
            .is_some_and(|c| c.intersect(dest).is_some());
        if cursor_overlap {
            self.cursor.restore(&mut self.screen);
        }
        let resource = &self.resources[&id];
        let output = self.primary.as_mut().unwrap_or(&mut self.screen);
        let bytes = area.width as usize * 4;
        for row in 0..area.height {
            let src = pixel_offset(area.x, area.y + row, resource.width);
            let dst = pixel_offset(dest.x, dest.y + row, WIDTH);
            output[dst..dst + bytes].copy_from_slice(&resource.pixels[src..src + bytes]);
        }
        self.repaint_overlays(dest);
        if cursor_overlap {
            self.cursor.draw(&mut self.screen);
        }
        self.dirty(dest);
    }

    fn viewport(&self) -> Rect {
        self.scanout.map_or(Rect { width: 0, height: 0, ..SCREEN }, |(_, r)| {
            Rect { width: r.width, height: r.height, ..SCREEN }
        })
    }

    fn repaint_overlays(&mut self, area: Rect) {
        let Some(primary) = self.primary.as_ref() else { return; };
        let bytes = area.width as usize * 4;
        for y in area.y..area.y + area.height {
            let start = pixel_offset(area.x, y, WIDTH);
            self.screen[start..start + bytes].copy_from_slice(&primary[start..start + bytes]);
        }
        let viewport = self.viewport();
        for overlay in self.overlays.iter().flatten() {
            if let Some(overlap) = overlay.bounds(viewport).and_then(|rect| rect.intersect(area)) {
                overlay.composite(&mut self.screen, overlap);
            }
        }
    }

    fn set_overlay(&mut self, req: &[u8]) -> Reply<()> {
        if req.len() != 68 { return Err(INVALID_PARAMETER); }
        let slot = word(req, 24)? as usize;
        if slot >= PLANES { return Err(INVALID_PARAMETER); }
        let id = word(req, 28)?;
        let viewport = self.viewport();
        let next = if id == 0 {
            None
        } else {
            if self.scanout.is_none() { return Err(INVALID_SCANOUT); }
            let resource = self.resources.get(&id).ok_or(INVALID_RESOURCE)?;
            Some(Overlay::snapshot(req, resource)?)
        };
        let old_damage = self.overlays[slot].as_ref().and_then(|plane| plane.bounds(viewport));
        let new_damage = next.as_ref().and_then(|plane| plane.bounds(viewport));
        let area = match (old_damage, new_damage) {
            (Some(old), Some(new)) => Some(old.union(new)),
            (old, new) => old.or(new),
        };
        let mut initial = None;
        if self.primary.is_none() && next.is_some() {
            let mut primary = Vec::new();
            primary.try_reserve_exact(self.screen.len()).map_err(|_| OUT_OF_MEMORY)?;
            initial = Some(primary);
        }
        let redraw_cursor = initial.is_some() || self.cursor.bounds().is_some_and(|cursor| {
            area.is_some_and(|area| cursor.intersect(area).is_some())
        });
        if redraw_cursor {
            self.cursor.restore(&mut self.screen);
        }
        if let Some(mut primary) = initial {
            primary.extend_from_slice(&self.screen);
            self.primary = Some(primary);
        }
        self.overlays[slot] = next;
        if let Some(area) = area {
            self.repaint_overlays(area);
            self.dirty(area);
        }
        if redraw_cursor {
            self.cursor.draw(&mut self.screen);
        }
        if self.overlays.iter().all(Option::is_none) {
            self.primary = None;
        }
        Ok(())
    }

    fn move_overlay(&mut self, req: &[u8]) -> Reply<()> {
        if req.len() != 36 { return Err(INVALID_PARAMETER); }
        let slot = word(req, 24)? as usize;
        let origin = [word(req, 28)? as i32, word(req, 32)? as i32];
        let viewport = self.viewport();
        let overlay = self.overlays.get_mut(slot).and_then(Option::as_mut).ok_or(INVALID_PARAMETER)?;
        let old = overlay.bounds(viewport);
        if !overlay.move_to(origin) {
            return Ok(());
        }
        let new = overlay.bounds(viewport);
        let redraw_cursor = self.cursor.bounds().is_some_and(|cursor| {
            [old, new].into_iter().flatten().any(|area| cursor.intersect(area).is_some())
        });
        if redraw_cursor {
            self.cursor.restore(&mut self.screen);
        }
        for area in [old, new].into_iter().flatten() {
            self.repaint_overlays(area);
            self.dirty(area);
        }
        if redraw_cursor {
            self.cursor.draw(&mut self.screen);
        }
        Ok(())
    }

    fn cursor_command(&mut self, req: &[u8]) -> Reply<()> {
        req.get(..56).ok_or(INVALID_PARAMETER)?;
        let command = word(req, 0)?;
        if !matches!(command, 0x300 | 0x301) || word(req, 24)? != 0 {
            return Err(INVALID_PARAMETER);
        }
        let id = word(req, 40)?;
        let hotspot = (word(req, 44)?, word(req, 48)?);
        if command == 0x300 && id != 0 {
            let image = self.resources.get(&id).ok_or(INVALID_RESOURCE)?;
            if (image.width, image.height) != (64, 64) || hotspot.0 >= 64 || hotspot.1 >= 64 {
                return Err(INVALID_PARAMETER);
            }
        }
        if let Some(old) = self.cursor.restore(&mut self.screen) {
            self.dirty(old);
        }
        if command == 0x300 {
            self.cursor.hotspot = hotspot;
            self.cursor.image.clear();
            if id != 0 {
                self.cursor.image = self.resources[&id].cursor_image();
            }
        }
        self.cursor.position = (word(req, 28)?, word(req, 32)?);
        if self.scanout.is_some() {
            if let Some(new) = self.cursor.draw(&mut self.screen) {
                self.dirty(new);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
