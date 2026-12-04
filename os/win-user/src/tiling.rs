use dcpu32_gdi::{DcHandle, Gdi, Region, RegionKind, SurfaceSnapshot};

use crate::{
    menu_bar::rect_size,
    paint::ClientPixels,
    rects::FRAME_STROKE,
    system_metrics::CAPTION_HEIGHT,
    windows::{check_rect, origin},
    Error, Point, Rect, User, WindowHandle, MAX_WINDOWS, WM_MOVE, WM_SIZE,
};

// USER 04:04B7 derives these from the CDMAGDA caption bitmaps and border.
const MIN_COLUMN_WIDTH: i32 = 3 * (26 / 2 + 13);
const MIN_ROW_HEIGHT: i32 = CAPTION_HEIGHT + FRAME_STROKE;

/// The column selected when showing a tiled window.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TileColumn {
    Numbered(u8),
    Rightmost,
    NewRightmost,
}

#[derive(Clone, Copy)]
struct Tile {
    window: WindowHandle,
    rect: Rect,
    moved: bool,
    resized: bool,
    // The outer option distinguishes a calculated default from an unchanged tile.
    client: Option<Option<Rect>>,
    old_client: Option<Rect>,
    previous_client: Option<Rect>,
    committed_client: Option<Rect>,
}

pub(crate) struct Layout {
    tiles: [Tile; MAX_WINDOWS],
    len: usize,
    descendant_moves: [Option<(WindowHandle, Point)>; MAX_WINDOWS],
}

pub(crate) enum TiledDrop {
    Icon(Rect),
    Replace(WindowHandle, Rect),
    Layout(Layout, Rect),
}

impl TiledDrop {
    pub(crate) fn bounds(&self) -> Rect {
        match self {
            Self::Icon(rect) | Self::Replace(_, rect) | Self::Layout(_, rect) => *rect,
        }
    }
}

enum DropEdge {
    Top,
    Bottom,
    Left,
    Right,
}

fn tile_drop_edge(rect: Rect, point: Point) -> Option<DropEdge> {
    // Half the OEM CDMAGDA icon pitch for each axis (USER 0C:106A).
    const EDGE: i32 = 16;
    if point.y - rect.top < EDGE {
        Some(DropEdge::Top)
    } else if rect.bottom - point.y <= EDGE {
        Some(DropEdge::Bottom)
    } else if point.x - rect.left < EDGE {
        Some(DropEdge::Left)
    } else if rect.right - point.x <= EDGE {
        Some(DropEdge::Right)
    } else {
        None
    }
}

// USER.388 walks one column until the target or the end of its row chain.
fn rows_before(column: &[Tile], target: Option<WindowHandle>) -> &[Tile] {
    let end = column.iter().position(|tile| Some(tile.window) == target).unwrap_or(column.len());
    &column[..end]
}

impl Layout {
    fn new() -> Self {
        Self {
            tiles: [Tile {
                window: WindowHandle::DESKTOP,
                rect: Rect::new(0, 0, 0, 0),
                moved: false,
                resized: false,
                client: None,
                old_client: None,
                previous_client: None,
                committed_client: None,
            }; MAX_WINDOWS],
            len: 0,
            descendant_moves: [None; MAX_WINDOWS],
        }
    }

    fn push(&mut self, window: WindowHandle, rect: Rect) {
        self.tiles[self.len] = Tile {
            window,
            rect,
            moved: false,
            resized: false,
            client: None,
            old_client: None,
            previous_client: None,
            committed_client: None,
        };
        self.len += 1;
    }

    fn column_at(&self, x: i32) -> TileColumn {
        let index = self.tiles[..self.len]
            .chunk_by(|left, right| left.rect.left == right.rect.left)
            .take_while(|column| column[0].rect.right <= x)
            .count();
        TileColumn::Numbered(index as u8)
    }

    fn insert(
        &mut self,
        window: WindowHandle,
        area: Rect,
        column: TileColumn,
    ) -> Result<(), Error> {
        let mut starts = [0; MAX_WINDOWS];
        let mut columns = 0;
        for tile in &self.tiles[..self.len] {
            if columns == 0 || starts[columns - 1] != tile.rect.left {
                starts[columns] = tile.rect.left;
                columns += 1;
            }
        }
        let index = match column {
            TileColumn::Numbered(index) => usize::from(index).min(columns),
            TileColumn::Rightmost => columns.saturating_sub(1),
            TileColumn::NewRightmost => columns,
        };
        let rect = if columns == 0 {
            area
        } else if index < columns {
            self.append_row(starts[index], area)?
        } else {
            self.append_column(&starts[..columns], area)?
        };
        self.push(window, rect);
        Ok(())
    }

    pub(crate) fn window_bounds(&self, window: WindowHandle) -> Option<Rect> {
        self.tiles[..self.len].iter().find(|tile| tile.window == window).map(|tile| tile.rect)
    }

    fn fit_column_heights(&mut self, bottom: i32) -> Result<bool, Error> {
        let mut changed = false;
        for column in self.tiles[..self.len].chunk_by_mut(|a, b| a.rect.left == b.rect.left) {
            if column.last().unwrap().rect.bottom != bottom {
                resize_rows(column, column[0].rect.top, bottom)?;
                changed = true;
            }
        }
        Ok(changed)
    }

    fn append_row(&mut self, left: i32, area: Rect) -> Result<Rect, Error> {
        let tiles = &mut self.tiles[..self.len];
        let first = tiles.partition_point(|tile| tile.rect.left < left);
        let end = tiles.partition_point(|tile| tile.rect.left <= left);
        let (last, rows) = tiles[first..end].split_last_mut().unwrap();
        let last = &mut last.rect;
        let mut rect = *last;
        if last.bottom - last.top > 1 {
            rect.top = last.top + (last.bottom - last.top) / 2;
            last.bottom = rect.top;
        } else {
            let count = rows.len() + 2;
            let height = partition(area.bottom, count)?;
            let mut top = 0;
            for row in rows {
                row.rect.top = top;
                top += height;
                row.rect.bottom = top;
            }
            last.top = top;
            rect.top = top + height;
            last.bottom = rect.top;
        }
        Ok(rect)
    }

    fn append_column(&mut self, starts: &[i32], area: Rect) -> Result<Rect, Error> {
        let last = *starts.last().unwrap();
        let mut rect = area;
        if area.right - last > 1 {
            rect.left = last + (area.right - last) / 2;
            for tile in self.tiles[..self.len]
                .iter_mut()
                .filter(|tile| tile.rect.left == last)
            {
                tile.rect.right = rect.left;
            }
        } else {
            let width = partition(area.right, starts.len() + 1)?;
            for tile in &mut self.tiles[..self.len] {
                let index = starts.binary_search(&tile.rect.left).unwrap() as i32;
                tile.rect.left = index * width;
                tile.rect.right = (index + 1) * width;
            }
            rect.left = starts.len() as i32 * width;
        }
        Ok(rect)
    }

    fn remove(&mut self, window: WindowHandle) -> bool {
        let Some(index) = self.tiles[..self.len]
            .iter()
            .position(|tile| tile.window == window)
        else {
            return false;
        };
        let removed = self.tiles[index].rect;
        self.tiles.copy_within(index + 1..self.len, index);
        self.len -= 1;
        let tiles = &mut self.tiles[..self.len];
        if let Some(row) = tiles
            .iter_mut()
            .find(|tile| tile.rect.left == removed.left && tile.rect.bottom == removed.top)
        {
            row.rect.bottom = removed.bottom;
        } else if let Some(row) = tiles
            .iter_mut()
            .find(|tile| tile.rect.left == removed.left && tile.rect.top == removed.bottom)
        {
            row.rect.top = removed.top;
        } else if removed.left > 0 {
            for tile in tiles
                .iter_mut()
                .filter(|tile| tile.rect.right == removed.left)
            {
                tile.rect.right = removed.right;
            }
        } else {
            for tile in tiles
                .iter_mut()
                .filter(|tile| tile.rect.left == removed.right)
            {
                tile.rect.left = removed.left;
            }
        }
        true
    }

    fn insert_drop(
        &mut self,
        window: WindowHandle,
        target: WindowHandle,
        edge: DropEdge,
        area: Rect,
    ) -> Result<Rect, Error> {
        let tiles = &mut self.tiles[..self.len];
        let index = tiles
            .iter()
            .position(|tile| tile.window == target)
            .ok_or(Error::InvalidWindow)?;
        let rect = tiles[index].rect;
        let destination = match edge {
            DropEdge::Top | DropEdge::Bottom => {
                let after = matches!(edge, DropEdge::Bottom);
                if rect.bottom - rect.top > 1 {
                    let split = rect.top + (rect.bottom - rect.top) / 2;
                    if after {
                        tiles[index].rect.bottom = split;
                        Rect::new(rect.left, split, rect.right, rect.bottom)
                    } else {
                        tiles[index].rect.top = split;
                        Rect::new(rect.left, rect.top, rect.right, split)
                    }
                } else {
                    let first = tiles.partition_point(|tile| tile.rect.left < rect.left);
                    let end = tiles.partition_point(|tile| tile.rect.left <= rect.left);
                    let count = end - first + 1;
                    let height = partition(area.bottom, count)?;
                    let new_index = index - first + usize::from(after);
                    for (index, row) in tiles[first..end].iter_mut().enumerate() {
                        let index = index + usize::from(index >= new_index);
                        row.rect.top = index as i32 * height;
                        row.rect.bottom = if index + 1 == count {
                            area.bottom
                        } else {
                            row.rect.top + height
                        };
                    }
                    let top = new_index as i32 * height;
                    let bottom = if new_index + 1 == count {
                        area.bottom
                    } else {
                        top + height
                    };
                    Rect::new(rect.left, top, rect.right, bottom)
                }
            }
            DropEdge::Left | DropEdge::Right => {
                let same_column = |a: &Tile, b: &Tile| a.rect.left == b.rect.left;
                let columns = tiles.chunk_by(same_column);
                let count = columns.clone().count() + 1;
                let new_index = columns
                    .take_while(|column| column[0].rect.left < rect.left)
                    .count()
                    + usize::from(matches!(edge, DropEdge::Right));
                let width = partition(area.right, count)?;
                for (index, column) in tiles.chunk_by_mut(same_column).enumerate() {
                    let index = index + usize::from(index >= new_index);
                    let left = index as i32 * width;
                    let right = if index + 1 == count {
                        area.right
                    } else {
                        left + width
                    };
                    for tile in column {
                        tile.rect.left = left;
                        tile.rect.right = right;
                    }
                }
                let left = new_index as i32 * width;
                let right = if new_index + 1 == count {
                    area.right
                } else {
                    left + width
                };
                Rect::new(left, area.top, right, area.bottom)
            }
        };
        self.push(window, destination);
        Ok(destination)
    }

    fn resize(&mut self, window: WindowHandle, rect: Rect) -> Result<(), Error> {
        let tiles = &mut self.tiles[..self.len];
        let original = tiles
            .iter()
            .find(|tile| tile.window == window)
            .ok_or(Error::InvalidWindow)?
            .rect;
        let first = tiles.partition_point(|tile| tile.rect.left < original.left);
        let end = tiles.partition_point(|tile| tile.rect.left <= original.left);
        let (before, tiles) = tiles.split_at_mut(first);
        let (column, after) = tiles.split_at_mut(end - first);
        if rect.right - rect.left < MIN_COLUMN_WIDTH.min(original.right - original.left)
            || rect.bottom - rect.top < MIN_ROW_HEIGHT.min(original.bottom - original.top)
        {
            return Err(Error::Capacity);
        }
        if rect.left != original.left {
            let neighbor = before.last().ok_or(Error::Unsupported)?.rect.left;
            let start = if rect.left - neighbor >= MIN_COLUMN_WIDTH {
                before.partition_point(|tile| tile.rect.left < neighbor)
            } else {
                0
            };
            let left = before[start].rect.left;
            resize_columns(&mut before[start..], left, rect.left)?;
        }
        if rect.right != original.right {
            let neighbor = after.first().ok_or(Error::Unsupported)?.rect.right;
            let end = if neighbor - rect.right >= MIN_COLUMN_WIDTH {
                after.partition_point(|tile| tile.rect.right <= neighbor)
            } else {
                after.len()
            };
            let right = after[end - 1].rect.right;
            resize_columns(&mut after[..end], rect.right, right)?;
        }
        let row = rows_before(column, Some(window)).len();
        if rect.top != original.top {
            let neighbor = row.checked_sub(1).ok_or(Error::Unsupported)?;
            let start = if rect.top - column[neighbor].rect.top > MIN_ROW_HEIGHT {
                neighbor
            } else {
                0
            };
            let top = column[start].rect.top;
            resize_rows(&mut column[start..row], top, rect.top)?;
        }
        if rect.bottom != original.bottom {
            let next = row + 1;
            let neighbor = column.get(next).ok_or(Error::Unsupported)?;
            let end = if neighbor.rect.bottom - rect.bottom > MIN_ROW_HEIGHT {
                next + 1
            } else {
                column.len()
            };
            let bottom = column[end - 1].rect.bottom;
            resize_rows(&mut column[next..end], rect.bottom, bottom)?;
        }
        for tile in &mut *column {
            tile.rect.left = rect.left;
            tile.rect.right = rect.right;
        }
        column[row].rect = rect;
        Ok(())
    }

    pub(crate) fn prepare(&mut self, user: &mut User) -> Result<(), Error> {
        user.with_client_layout_preparation(|user| {
            for tile in &mut self.tiles[..self.len] {
                let window = user.window(tile.window)?;
                if user.is_fullscreen(tile.window)
                    || (window.rect == tile.rect && window.icon_rect.is_none()
                        && !window.menu_layout_applies_on_show())
                {
                    continue;
                }
                tile.client = Some(user.request_display_client_override(tile.window, tile.rect)?);
            }
            for tile in &self.tiles[..self.len] {
                if let Some(client) = tile.client {
                    user.validate_prepared_client(tile.window, tile.rect, client)?;
                } else {
                    user.validate_window_move(tile.window, tile.rect)?;
                }
            }
            Ok(())
        })
    }

    pub(crate) fn prepared_tile(&self, window: WindowHandle) -> Option<(Rect, Option<Option<Rect>>)> {
        self.tiles[..self.len].iter().find(|tile| tile.window == window)
            .map(|tile| (tile.rect, tile.client))
    }

    pub(crate) fn commit(&mut self, user: &mut User) {
        self.commit_after(user, None);
    }

    fn commit_after(&mut self, user: &mut User, previous: Option<&Self>) {
        self.descendant_moves.fill(None);
        let mut moves = self.descendant_moves.iter_mut();
        for tile in &mut self.tiles[..self.len] {
            if let Some(zoom) = user.zoom.as_mut().filter(|zoom| zoom.window == tile.window) {
                zoom.normal = tile.rect;
                continue;
            }
            let old_client = user.client_screen_rect(tile.window).unwrap();
            let window = user.window_mut(tile.window).unwrap();
            // Reuse the pre-removal bounds only if no callback superseded that commit.
            let initial_client = previous.and_then(|layout| {
                layout.tiles[..layout.len].iter().find(|prior| {
                    prior.window == tile.window && prior.rect == window.rect
                        && prior.committed_client == Some(old_client)
                }).and_then(|prior| prior.previous_client)
            }).unwrap_or(old_client);
            tile.previous_client = Some(initial_client);
            if window.icon_rect.is_some() {
                window.set_icon_placement(None);
                tile.resized = true;
            }
            window.replace_rect(tile.rect);
            if let Some(client) = tile.client {
                window.finish_deferred_menu_layout();
                window.client_override = client;
            }
            let client = user.client_screen_rect(tile.window).unwrap();
            tile.moved = origin(initial_client) != origin(client);
            tile.resized |= rect_size(initial_client) != rect_size(client);
            tile.committed_client = Some(client);
            if tile.moved {
                user.collect_descendant_origins(tile.window, &mut moves);
            }
        }
        user.invalidate_desktop();
    }

    #[inline(never)]
    pub(crate) fn commit_removal(
        &mut self,
        user: &mut User,
        display: Option<(&mut Gdi<'_>, DcHandle)>,
        remove: impl Fn(&mut User),
    ) {
        // The dispatch path clears exposed desktop background after teardown.
        let display = display.filter(|_| self.len != 0);
        let _ = self.with_preserved_pixels(user, display, |layout, user| {
            remove(user);
            layout.commit(user);
            Ok(())
        });
    }

    pub(crate) fn commit_on_display(
        &mut self,
        user: &mut User,
        display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<(), Error> {
        self.with_preserved_pixels(user, display, |layout, user| {
            layout.commit(user);
            Ok(())
        })
    }

    #[inline(never)]
    pub(crate) fn with_preserved_pixels<T>(
        &mut self,
        user: &mut User,
        display: Option<(&mut Gdi<'_>, DcHandle)>,
        apply: impl Fn(&mut Self, &mut User) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let Some((gdi, dc)) = display else { return apply(self, user) };
        let result = if self.len == 0 {
            let result = apply(self, user)?;
            user.erase_tiled_background(user.tiled_area(), gdi, dc)?;
            result
        } else {
            self.apply_with_tile_sources(user, gdi, dc, apply)?
        };
        user.refresh_display_dcs(None, gdi, dc)?;
        Ok(result)
    }

    // Only populated layouts need the region and surface-snapshot workspace.
    #[inline(never)]
    fn apply_with_tile_sources<T>(
        &mut self,
        user: &mut User,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
        apply: impl Fn(&mut Self, &mut User) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let mut valid = Region::EMPTY;
        if self.capture_tile_sources(user, dc, &mut valid).is_ok()
            && valid.kind() != RegionKind::Empty
        {
            if let Ok(result) = gdi.with_surface_snapshot(dc, |gdi, snapshot| {
                let result = apply(self, user)?;
                self.copy_tile_pixels(user, gdi, dc, &valid, snapshot);
                Ok(result)
            }) {
                return result;
            }
        }
        apply(self, user)
    }

    #[inline(never)]
    fn capture_tile_sources(
        &mut self,
        user: &User,
        display: DcHandle,
        valid: &mut Region,
    ) -> Result<(), Error> {
        let mut source = Region::EMPTY;
        for tile in &mut self.tiles[..self.len] {
            if user.is_iconic(tile.window) {
                continue;
            }
            let bounds = user.capture_client_region(tile.window, display, &mut source)?;
            if source.kind() != RegionKind::Empty {
                tile.old_client = Some(bounds);
                valid.extend_disjoint(&source)?;
            }
        }
        Ok(())
    }

    #[inline(never)]
    fn copy_tile_pixels(
        &self,
        user: &mut User,
        gdi: &mut Gdi<'_>,
        display: DcHandle,
        valid: &Region,
        snapshot: &SurfaceSnapshot<'_>,
    ) {
        for tile in &self.tiles[..self.len] {
            if let Some(old) = tile.old_client {
                let mut source = ClientPixels { origin: origin(old), size: rect_size(old), valid: *valid };
                source.valid.intersect_rect(old);
                let _ = user.preserve_client_pixels(tile.window, &mut source, gdi, display, Some(snapshot));
            }
        }
    }

    fn validate(&self, user: &User) -> Result<(), Error> {
        for tile in &self.tiles[..self.len] {
            user.validate_window_move(tile.window, tile.rect)?;
        }
        Ok(())
    }

    pub(crate) fn notify(&self, user: &mut User) {
        let _ = user.sync_session_top_level();
        if user.menu_popup.is_some_and(|popup| {
            self.tiles[..self.len]
                .iter()
                .any(|tile| tile.window == popup.owner && (tile.moved || tile.resized))
        }) {
            user.end_menu();
        }
        for tile in &self.tiles[..self.len] {
            let Some(committed) = tile.committed_client else { continue };
            let current_client = |user: &User| {
                let window = user.window(tile.window).ok()?;
                if window.rect != tile.rect || !window.tiled || window.destroying
                    || !window.visible || window.icon_rect.is_some() || user.is_fullscreen(tile.window)
                {
                    return None;
                }
                user.client_screen_rect(tile.window).ok()
            };
            let position = origin(committed);
            if tile.moved && current_client(user).is_some_and(|rect| origin(rect) == position) {
                user.notify_point(tile.window, WM_MOVE, position);
            }
            let size = rect_size(committed);
            if tile.resized && current_client(user).is_some_and(|rect| rect_size(rect) == size) {
                user.notify_point(tile.window, WM_SIZE, size);
            }
        }
        user.notify_committed_descendant_moves(&self.descendant_moves);
    }
}

fn resize_columns(tiles: &mut [Tile], mut left: i32, right: i32) -> Result<(), Error> {
    let same_column = |a: &Tile, b: &Tile| a.rect.left == b.rect.left;
    let count = tiles.chunk_by(same_column).count();
    let width = partition(right - left, count)?;
    for (index, column) in tiles.chunk_by_mut(same_column).enumerate() {
        let end = if index + 1 == count {
            right
        } else {
            left + width
        };
        for tile in column {
            tile.rect.left = left;
            tile.rect.right = end;
        }
        left = end;
    }
    Ok(())
}

fn resize_rows(rows: &mut [Tile], mut top: i32, bottom: i32) -> Result<(), Error> {
    let count = rows.len();
    let weight = rows.last().unwrap().rect.bottom - rows[0].rect.top;
    let height = partition(bottom - top, count)?;
    let remaining = bottom - top - MIN_ROW_HEIGHT * count as i32;
    for (index, tile) in rows.iter_mut().enumerate() {
        let old_height = tile.rect.bottom - tile.rect.top;
        let height = if remaining <= 0 {
            height
        } else if remaining > weight {
            old_height
        } else {
            MIN_ROW_HEIGHT + crate::mul_div(old_height, remaining, weight)?
        };
        let end = if index + 1 == count {
            bottom
        } else {
            top + height
        };
        tile.rect.top = top;
        tile.rect.bottom = end;
        top = end;
    }
    Ok(())
}

fn partition(extent: i32, count: usize) -> Result<i32, Error> {
    let length = extent / count as i32;
    (length > 0).then_some(length).ok_or(Error::Capacity)
}

impl User {
    pub(crate) fn tiled_area(&self) -> Rect {
        let band = match self.zoom {
            None => self.icon_band_height(),
            Some(zoom) => {
                let class_reserves = self.get_class_word(zoom.window, crate::GCW_STYLE)
                    .is_ok_and(|style| style & crate::CS_KEYCVTWINDOW != 0);
                let converter_visible = self.convert_window.is_some_and(|window| self.is_window_visible(window));
                if class_reserves || converter_visible { self.convert_window_height } else { 0 }
            }
        };
        self.tiled_area_with_band(band)
    }

    fn tiled_area_with_band(&self, band: i32) -> Rect {
        let mut area = self.get_client_rect(WindowHandle::DESKTOP).unwrap();
        area.bottom -= band.min(area.bottom - 1);
        area
    }

    fn normal_tiled_area_after_open(&self, window: WindowHandle) -> Rect {
        self.tiled_area_with_band(self.icon_band_height_after_open(window))
    }

    fn tiled_area_after_open(&self, window: WindowHandle) -> Rect {
        if self.zoom.is_some() {
            self.tiled_area()
        } else {
            self.normal_tiled_area_after_open(window)
        }
    }

    pub(crate) fn plan_tiled_resize(
        &self,
        window: WindowHandle,
        rect: Rect,
    ) -> Result<Layout, Error> {
        check_rect(rect)?;
        let area = self.tiled_area();
        if rect.intersection(area) != rect {
            return Err(Error::Capacity);
        }
        let mut layout = self.tiled_layout();
        layout.resize(window, rect)?;
        layout.validate(self)?;
        Ok(layout)
    }

    pub(crate) fn plan_tiled_drop(
        &self,
        window: WindowHandle,
        point: Point,
    ) -> Option<TiledDrop> {
        let area = self.tiled_area();
        let iconic = self.is_iconic(window);
        if point.y >= area.bottom {
            return self.icon_drop_bounds(window, point).map(TiledDrop::Icon);
        }
        if !area.contains(point) {
            return None;
        }
        // Hit-test against the current band; an icon loses its slot once opened.
        let area = if iconic { self.tiled_area_after_open(window) } else { area };
        let mut layout = self.tiled_layout();
        let Some(target) = layout.tiles[..layout.len]
            .iter()
            .position(|tile| tile.rect.contains(point))
        else {
            if layout.len == 0 && iconic {
                layout.push(window, area);
                layout.validate(self).ok()?;
                return Some(TiledDrop::Layout(layout, area));
            }
            return None;
        };
        let mut target = layout.tiles[target];
        let edge = tile_drop_edge(target.rect, point);
        if let Some(source) = layout.tiles[..layout.len]
            .iter()
            .copied()
            .find(|tile| tile.window == window)
        {
            let same_column = source.rect.left == target.rect.left;
            let column_drop = matches!(edge, Some(DropEdge::Left | DropEdge::Right));
            let peer = layout.tiles[..layout.len]
                .iter()
                .copied()
                .find(|tile| tile.rect.left == source.rect.left && tile.window != window);
            if source.window == target.window {
                if !column_drop {
                    return None;
                }
                target = peer?;
            } else if same_column
                && (matches!(edge, Some(DropEdge::Top))
                    && source.rect.bottom == target.rect.top
                    || matches!(edge, Some(DropEdge::Bottom))
                        && target.rect.bottom == source.rect.top)
                || peer.is_none()
                    && (matches!(edge, Some(DropEdge::Left))
                        && source.rect.right == target.rect.left
                        || matches!(edge, Some(DropEdge::Right))
                            && target.rect.right == source.rect.left)
            {
                return None;
            }
        }
        let bounds = if let Some(edge) = edge {
            layout.remove(window);
            layout.insert_drop(window, target.window, edge, area).ok()?
        } else if iconic {
            self.validate_window_move(window, target.rect).ok()?;
            return Some(TiledDrop::Replace(target.window, target.rect));
        } else {
            let source = layout.tiles[..layout.len]
                .iter()
                .position(|tile| tile.window == window)?;
            let source_rect = layout.tiles[source].rect;
            layout.tiles[source].rect = target.rect;
            layout.tiles[..layout.len]
                .iter_mut()
                .find(|tile| tile.window == target.window)?
                .rect = source_rect;
            target.rect
        };
        layout.validate(self).ok()?;
        Some(TiledDrop::Layout(layout, bounds))
    }

    pub(crate) fn apply_tiled_drop(
        &mut self,
        window: WindowHandle,
        drop: TiledDrop,
        display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<(), Error> {
        match drop {
            TiledDrop::Icon(rect) => self.place_icon(window, rect, display),
            TiledDrop::Replace(target, _) => self.swap_tiled_window(window, target, true),
            TiledDrop::Layout(mut layout, _) => {
                if self.is_iconic(window) {
                    self.commit_tiled_open(window, layout, true, display)
                } else {
                    layout.prepare(self)?;
                    layout.commit_on_display(self, display)?;
                    layout.notify(self);
                    Ok(())
                }
            }
        }
    }

    pub(crate) fn reopen_tiled_window(
        &mut self,
        window: WindowHandle,
        activate: bool,
        display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<(), Error> {
        self.open_tiled_window(window, None, activate, display)
    }

    pub(crate) fn has_single_tile(&self) -> bool {
        self.windows.iter().flatten().filter(|window| window.is_layout_tile()).take(2).count() == 1
    }

    pub(crate) fn tile_rect(&self, window: &crate::Window) -> Rect {
        self.zoom.filter(|zoom| zoom.window == window.handle).map_or(window.rect, |zoom| zoom.normal)
    }

    pub(crate) fn ordered_tiles(&self) -> impl DoubleEndedIterator<Item = &crate::Window> {
        let mut tiles = [None; MAX_WINDOWS];
        let mut count = 0;
        for window in self.windows.iter().flatten().filter(|window| window.is_layout_tile()) {
            tiles[count] = Some(window);
            count += 1;
        }
        tiles[..count].sort_unstable_by_key(|entry| {
            let rect = self.tile_rect(entry.unwrap());
            (rect.left, rect.top)
        });
        tiles.into_iter().take(count).flatten()
    }

    /// USER.388. A missing target (including one in another column) selects the last row.
    pub fn previous_tiled_window(&self, column: u32, target: Option<WindowHandle>) -> Option<WindowHandle> {
        let layout = self.tiled_layout();
        let rows = layout.tiles[..layout.len]
            .chunk_by(|a, b| a.rect.left == b.rect.left)
            .nth(column as usize)?;
        rows_before(rows, target).last().map(|tile| tile.window)
    }

    fn tiled_layout(&self) -> Layout {
        let mut layout = Layout::new();
        for window in self.ordered_tiles() {
            layout.push(window.handle, self.tile_rect(window));
        }
        layout
    }

    pub(crate) fn tiled_removal(&self, window: WindowHandle) -> Result<Option<Layout>, Error> {
        if !self.window(window)?.tiled {
            return Ok(None);
        }
        let mut layout = self.tiled_layout();
        if !layout.remove(window) {
            return Ok(None);
        }
        layout.validate(self)?;
        Ok(Some(layout))
    }

    pub(crate) fn normal_columns_need_refit(&self) -> bool {
        let bottom = self.tiled_area_with_band(self.icon_band_height()).bottom;
        let mut column = None;
        self.ordered_tiles().rev().any(|tile| {
            let rect = self.tile_rect(tile);
            let last_row = column != Some(rect.left);
            column = Some(rect.left);
            last_row && rect.bottom != bottom
        })
    }

    #[inline(never)]
    pub(crate) fn restore_refitted_fullscreen(
        &mut self, window: WindowHandle, display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<(), Error> {
        let mut layout = self.tiled_layout();
        let bottom = self.tiled_area_with_band(self.icon_band_height()).bottom;
        // A band can grow while the normal columns are covered. Keep the saved
        // geometry if fitting would require a row shorter than one pixel.
        let layout = match layout.fit_column_heights(bottom) {
            Ok(true) => {
                layout.prepare(self)?;
                Some(&mut layout)
            }
            Ok(false) | Err(Error::Capacity) => None,
            Err(error) => return Err(error),
        };
        self.restore_fullscreen_with_layout(window, display, layout)
    }

    #[inline(never)]
    pub(crate) fn refit_surviving_tiles(
        &mut self, previous: Option<&Layout>, display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<bool, Error> {
        if self.zoom.is_some() {
            return Ok(false);
        }
        let mut layout = self.tiled_layout();
        if !layout.fit_column_heights(self.tiled_area().bottom)? {
            return Ok(false);
        }
        layout.prepare(self)?;
        let _ = layout.with_preserved_pixels(self, display, |layout, user| {
            layout.commit_after(user, previous);
            Ok(())
        });
        layout.notify(self);
        Ok(true)
    }

    pub(crate) fn tiled_insertion(
        &self,
        window: WindowHandle,
        column: TileColumn,
    ) -> Result<Layout, Error> {
        self.plan_tiled_window(window, Some(column), self.tiled_area_after_open(window))
    }

    fn plan_tiled_window(
        &self,
        window: WindowHandle,
        column: Option<TileColumn>,
        area: Rect,
    ) -> Result<Layout, Error> {
        let mut layout = self.tiled_layout();
        let column = match (column, self.window(window)?.icon_rect) {
            (Some(column), _) => column,
            (None, Some(icon)) => layout.column_at(icon.left),
            (None, None) => TileColumn::Rightmost,
        };
        if self.zoom.is_none() {
            layout.fit_column_heights(area.bottom)?;
        }
        layout.insert(window, area, column)?;
        layout.validate(self)?;
        Ok(layout)
    }

    pub(crate) fn open_in_column(
        &mut self,
        window: WindowHandle,
        column: TileColumn,
        activate: bool,
        display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<(), Error> {
        self.open_tiled_window(window, Some(column), activate, display)
    }

    fn open_tiled_window(
        &mut self,
        window: WindowHandle,
        column: Option<TileColumn>,
        activate: bool,
        mut display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<(), Error> {
        self.check_client_layout_change(window)?;
        let normal_area = self.normal_tiled_area_after_open(window);
        let mut layout = self.plan_tiled_window(window, column, normal_area)?;
        if let Some(zoom) = self.zoom {
            let restore_display = display.as_mut().map(|(gdi, dc)| (&mut **gdi, *dc));
            self.restore_fullscreen(zoom.window, restore_display)?;
            let node = self.window(window)?;
            if node.destroying || node.visible && node.icon_rect.is_none() {
                return Ok(());
            }
            let normal_area = self.normal_tiled_area_after_open(window);
            layout = self.plan_tiled_window(window, column, normal_area)?;
        }
        self.commit_tiled_open(window, layout, activate, display)
    }

    fn commit_tiled_open(
        &mut self,
        window: WindowHandle,
        mut layout: Layout,
        activate: bool,
        display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<(), Error> {
        if self.window(window)?.destroying {
            return Err(Error::InvalidWindow);
        }
        layout.prepare(self)?;
        let was_iconic = self.is_iconic(window);
        let (previous, previous_zoom) = layout.with_preserved_pixels(self, display, |layout, user| {
            let node = user.window_mut(window)?;
            node.tiled = true;
            layout.commit(user);
            user.raise_window(window)?;
            let previous_zoom = user.visible_fullscreen_window();
            let previous = user.update_window_visibility(window, true)?;
            Ok((previous, previous_zoom))
        })?;
        self.notify_window_visibility(window, true, previous, previous_zoom);
        if was_iconic && previous {
            self.notify_owned_popups(window, true);
        }
        layout.notify(self);
        if activate {
            self.activate_display_window(window)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::*;

    #[test]
    fn fullscreen_reserves_the_conversion_band_for_visible_popup_or_class_style() {
        let mut user = User::new(180, 110);
        let class = user.register_class(b"Conversion fullscreen", Class {
            procedure: User::def_window_proc,
        }).unwrap();
        let normal = Rect::new(10, 10, 100, 75);
        let window = user.create_window(WindowSpec {
            class, parent: None, rect: normal, title: b"", visible: true,
        }).unwrap();
        user.set_convert_window_height(24).unwrap();
        let converter = user.create_convert_window(class, 0).unwrap();
        user.show_window_mode(window, ShowWindowMode::Fullscreen).unwrap();
        assert_eq!(user.get_window_rect(window), Ok(Rect::new(0, 0, 180, 110)));
        assert_eq!(user.tiled_area().bottom, 110);
        user.show_convert_window(converter, 4).unwrap();
        assert_eq!(user.tiled_area().bottom, 86);
        user.set_convert_window_height(30).unwrap();
        assert_eq!(user.tiled_area().bottom, 80);
        user.show_convert_window(converter, 0).unwrap();
        assert_eq!(user.tiled_area().bottom, 110);
        user.set_convert_window_height(24).unwrap();
        user.show_window_mode(window, ShowWindowMode::Open).unwrap();
        assert_eq!(user.get_window_rect(window), Ok(normal));
        assert_eq!(user.tiled_area().bottom, 82);

        user.show_convert_window(converter, 4).unwrap();
        user.show_window_mode(window, ShowWindowMode::Fullscreen).unwrap();
        assert_eq!(user.get_window_rect(window), Ok(Rect::new(0, 0, 180, 110)));
        assert_eq!(user.tiled_area().bottom, 86);
        assert!(user.is_window_visible(converter));
        user.show_window_mode(window, ShowWindowMode::Open).unwrap();
        assert_eq!(user.get_window_rect(window), Ok(normal));
        assert_eq!(user.tiled_area().bottom, 82);

        user.destroy_window(converter).unwrap();
        assert_eq!(user.set_class_word(window, GCW_STYLE, CS_KEYCVTWINDOW), Ok(0));
        assert_eq!(user.get_class_word(window, GCW_STYLE), Ok(CS_KEYCVTWINDOW));
        user.show_window_mode(window, ShowWindowMode::Fullscreen).unwrap();
        assert_eq!(user.get_window_rect(window), Ok(Rect::new(0, 0, 180, 110)));
        assert_eq!(user.tiled_area().bottom, 86);
        user.show_window_mode(window, ShowWindowMode::Open).unwrap();
        user.set_convert_window_height(i32::MAX).unwrap();
        user.show_window_mode(window, ShowWindowMode::Fullscreen).unwrap();
        assert_eq!(user.tiled_area().bottom, 1);
    }
}

impl crate::Window {
    pub(crate) fn is_layout_tile(&self) -> bool {
        self.tiled && self.visible && !self.destroying && self.icon_rect.is_none()
    }
}
