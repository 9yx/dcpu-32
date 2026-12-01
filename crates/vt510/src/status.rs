//! Status display state and the common view read by terminal frontends.
use crate::{Cell, Charsets, CursorStyle, LineSize, Screen, Terminal};

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(super) enum StatusType {
    Hidden = 0,
    Indicator = 1,
    Host = 2,
}

pub(super) struct StatusLine {
    pub mode: StatusType,
    pub selected: bool,
    pub editor: Screen,
    pub saved_charsets: Charsets,
}

impl StatusLine {
    pub fn new(main: &Screen) -> Self {
        Self {
            mode: StatusType::Indicator,
            selected: false,
            editor: Screen::status_line(main.cols()),
            saved_charsets: Charsets::unsaved_cursor(),
        }
    }

    pub fn set_type(&mut self, mode: StatusType, main: &mut Screen) {
        if self.mode == StatusType::Indicator && mode == StatusType::Host {
            self.editor.set_columns(main.cols());
        }
        self.mode = mode;
        if mode != StatusType::Host {
            self.selected = false;
        }
        main.reserve_status_line(mode != StatusType::Hidden);
    }
}

enum Row<'a> {
    Hidden,
    Indicator(String),
    Host(&'a Screen),
}

/// Read-only view of the visible page and its optional DEC status line.
pub struct Display<'a> {
    main: &'a Screen,
    status: Row<'a>,
    status_selected: bool,
}

impl Terminal {
    pub fn display(&self) -> Display<'_> {
        let main = &self.screen;
        let status = match self.status.mode {
            StatusType::Hidden => Row::Hidden,
            StatusType::Indicator => {
                let (row, col) = main.cursor();
                Row::Indicator(format!(
                    "{}({:02},{:03}) Printer: None",
                    main.active_page(), row + 1, col + 1
                ))
            }
            StatusType::Host => Row::Host(&self.status.editor),
        };
        Display { main, status, status_selected: self.status.selected }
    }
}

impl Display<'_> {
    pub fn cols(&self) -> usize {
        self.main.cols()
    }

    pub fn display_rows(&self) -> usize {
        self.main.display_rows() + usize::from(!matches!(self.status, Row::Hidden))
    }

    fn status_cell(&self, col: usize) -> Cell {
        match &self.status {
            Row::Hidden => Cell::default(),
            Row::Indicator(text) => Cell::new(
                text.as_bytes().get(col).map_or(' ', |&byte| char::from(byte)),
                Default::default(),
            ),
            Row::Host(editor) => editor.cells().get(col).copied().unwrap_or_default(),
        }
    }

    /// Return the cells of the visible area in display order.
    pub fn cells(&self) -> impl Iterator<Item = Cell> + '_ {
        let width = if matches!(self.status, Row::Hidden) { 0 } else { self.cols() };
        self.main.display_cells().iter().copied().chain((0..width).map(|col| self.status_cell(col)))
    }

    pub fn cell(&self, row: usize, col: usize) -> Cell {
        if row < self.main.display_rows() {
            self.main.display_cells()[row * self.cols() + col]
        } else {
            self.status_cell(col)
        }
    }

    pub fn display_line_size(&self, row: usize) -> LineSize {
        match self.status {
            Row::Host(editor) if row == self.main.display_rows() => editor.line_size(0),
            _ => self.main.display_line_size(row),
        }
    }

    pub fn display_cursor(&self) -> (usize, usize) {
        match self.status {
            Row::Host(editor) if self.status_selected => {
                (self.main.display_rows(), editor.cursor().1)
            }
            _ => self.main.display_cursor(),
        }
    }

    pub fn cursor_is_visible(&self) -> bool {
        if self.status_selected {
            self.main.cursor_visible
        } else {
            self.main.cursor_is_visible()
        }
    }

    pub fn cursor_style(&self) -> CursorStyle {
        self.main.cursor_style
    }

    pub fn cursor_blink(&self) -> bool {
        self.main.cursor_blink
    }

    pub fn reverse_video(&self) -> bool {
        self.main.reverse_video
    }
}
