use crate::{
    iconic::ICON_HEIGHT,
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
}

pub(crate) struct Layout {
    tiles: [Tile; MAX_WINDOWS],
    len: usize,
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

impl Layout {
    fn new() -> Self {
        Self {
            tiles: [Tile {
                window: WindowHandle::DESKTOP,
                rect: Rect::new(0, 0, 0, 0),
                moved: false,
                resized: false,
            }; MAX_WINDOWS],
            len: 0,
        }
    }

    fn push(&mut self, window: WindowHandle, rect: Rect) {
        self.tiles[self.len] = Tile {
            window,
            rect,
            moved: false,
            resized: false,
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
        let row = column
            .iter()
            .position(|tile| tile.window == window)
            .unwrap();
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

    pub(crate) fn commit(&mut self, user: &mut User) {
        for tile in &mut self.tiles[..self.len] {
            if let Some(zoom) = user.zoom.as_mut().filter(|zoom| zoom.window == tile.window) {
                zoom.normal = tile.rect;
                continue;
            }
            let window = user.window_mut(tile.window).unwrap();
            let client = window.client_rect();
            tile.moved = origin(window.rect) != origin(tile.rect);
            window.rect = tile.rect;
            tile.resized |= client != window.client_rect();
        }
        user.invalidate_desktop();
    }

    fn validate(&self, user: &User) -> Result<(), Error> {
        for tile in &self.tiles[..self.len] {
            user.validate_window_move(tile.window, tile.rect)?;
        }
        Ok(())
    }

    pub(crate) fn notify(&self, user: &mut User) {
        if user.menu_popup.is_some_and(|popup| {
            self.tiles[..self.len]
                .iter()
                .any(|tile| tile.window == popup.owner && (tile.moved || tile.resized))
        }) {
            user.end_menu();
        }
        for tile in &self.tiles[..self.len] {
            let matches_layout = |user: &User| {
                user.window(tile.window).is_ok_and(|window| {
                    window.rect == tile.rect
                        && window.tiled
                        && !window.destroying
                        && window.visible
                        && window.icon_rect.is_none()
                        && !user.is_fullscreen(tile.window)
                })
            };
            if tile.moved && matches_layout(user) {
                user.notify_point(
                    tile.window,
                    WM_MOVE,
                    origin(user.client_screen_rect(tile.window).unwrap()),
                );
            }
            if tile.resized && matches_layout(user) {
                let client = user.get_client_rect(tile.window).unwrap();
                user.notify_point(
                    tile.window,
                    WM_SIZE,
                    Point::new(client.right, client.bottom),
                );
            }
        }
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
            let rounded = i64::from(old_height) * i64::from(remaining) + i64::from(weight / 2);
            MIN_ROW_HEIGHT + (rounded / i64::from(weight)) as i32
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
        let mut area = self.get_client_rect(WindowHandle::DESKTOP).unwrap();
        area.bottom -= ICON_HEIGHT.min(area.bottom - 1);
        area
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
    ) -> Result<(), Error> {
        match drop {
            TiledDrop::Icon(rect) => self.place_icon(window, rect),
            TiledDrop::Replace(target, _) => self.swap_tiled_window(window, target, true),
            TiledDrop::Layout(mut layout, _) => {
                if self.is_iconic(window) {
                    self.commit_tiled_open(window, layout, true)
                } else {
                    layout.commit(self);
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
    ) -> Result<(), Error> {
        self.open_tiled_window(window, None, activate)
    }

    fn tiled_layout(&self) -> Layout {
        let mut layout = Layout::new();
        for window in self.windows.iter().flatten().filter(|window| {
            window.tiled && window.visible && !window.destroying && window.icon_rect.is_none()
        }) {
            let rect = self
                .zoom
                .filter(|zoom| zoom.window == window.handle)
                .map_or(window.rect, |zoom| zoom.normal);
            layout.push(window.handle, rect);
        }
        layout.tiles[..layout.len]
            .sort_unstable_by_key(|tile| (tile.rect.left, tile.rect.top));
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

    pub(crate) fn tiled_insertion(
        &self,
        window: WindowHandle,
        column: TileColumn,
    ) -> Result<Layout, Error> {
        self.plan_tiled_window(window, Some(column))
    }

    fn plan_tiled_window(
        &self,
        window: WindowHandle,
        column: Option<TileColumn>,
    ) -> Result<Layout, Error> {
        let area = self.tiled_area();
        let mut layout = self.tiled_layout();
        let column = match (column, self.window(window)?.icon_rect) {
            (Some(column), _) => column,
            (None, Some(icon)) => layout.column_at(icon.left),
            (None, None) => TileColumn::Rightmost,
        };
        layout.insert(window, area, column)?;
        layout.validate(self)?;
        Ok(layout)
    }

    pub(crate) fn open_in_column(
        &mut self,
        window: WindowHandle,
        column: TileColumn,
        activate: bool,
    ) -> Result<(), Error> {
        self.open_tiled_window(window, Some(column), activate)
    }

    fn open_tiled_window(
        &mut self,
        window: WindowHandle,
        column: Option<TileColumn>,
        activate: bool,
    ) -> Result<(), Error> {
        let mut layout = self.plan_tiled_window(window, column)?;
        if let Some(zoom) = self.zoom {
            self.restore_fullscreen(zoom.window)?;
            let node = self.window(window)?;
            if node.destroying || node.visible && node.icon_rect.is_none() {
                return Ok(());
            }
            layout = self.plan_tiled_window(window, column)?;
        }
        self.commit_tiled_open(window, layout, activate)
    }

    fn commit_tiled_open(
        &mut self,
        window: WindowHandle,
        mut layout: Layout,
        activate: bool,
    ) -> Result<(), Error> {
        let node = self.window_mut(window)?;
        if node.destroying {
            return Err(Error::InvalidWindow);
        }
        node.tiled = true;
        layout.tiles[layout.len - 1].resized = node.icon_rect.take().is_some();
        layout.commit(self);
        self.bring_window_to_top(window)?;
        self.set_window_visibility(window, true, self.visible_fullscreen_window())?;
        layout.notify(self);
        if activate {
            self.activate_display_window(window)?;
        }
        Ok(())
    }
}
