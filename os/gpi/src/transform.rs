//! OS/2 1.1 MATRIXLF, in row-vector order. The four linear coefficients
//! are signed 16.16 FIXED values. Translations and the final column are LONG.
use crate::{GpiError, GpiResult, Point};

const ONE: i32 = 1 << 16;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(C)]
pub struct MatrixLf(pub [i32; 9]);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MatrixMode {
    Replace,
    Add,
    Preempt,
}

impl MatrixLf {
    pub const IDENTITY: Self = Self([ONE, 0, 0, 0, ONE, 0, 0, 0, 1]);

    /// Missing trailing elements take their identity values.
    pub fn from_elements(elements: &[i32]) -> GpiResult<Self> {
        let mut matrix = Self::IDENTITY;
        matrix
            .0
            .get_mut(..elements.len())
            .ok_or(GpiError::INVALID_PARAMETER)?
            .copy_from_slice(elements);
        matrix.validate()?;
        Ok(matrix)
    }

    fn validate(self) -> GpiResult<()> {
        if (self.0[2], self.0[5], self.0[8]) != (0, 0, 1) {
            return Err(GpiError::INVALID_PARAMETER);
        }
        Ok(())
    }

    pub fn convert(self, point: Point) -> GpiResult<Point> {
        self.convert_with_bias(point, 0)
    }

    fn convert_rounded(self, point: Point) -> GpiResult<Point> {
        self.convert_with_bias(point, 1 << 15)
    }

    fn convert_with_bias(self, point: Point, bias: i64) -> GpiResult<Point> {
        self.validate()?;
        let calc = |column: usize| {
            let product = (i64::from(point.x) * i64::from(self.0[column]))
                .checked_add(i64::from(point.y) * i64::from(self.0[3 + column]))
                .and_then(|value| value.checked_add(bias))
                .ok_or(GpiError::INVALID_PARAMETER)?;
            i32::try_from((product >> 16) + i64::from(self.0[6 + column]))
                .map_err(|_| GpiError::INVALID_PARAMETER)
        };
        Ok(Point::new(calc(0)?, calc(1)?))
    }

    pub fn then(self, next: Self) -> GpiResult<Self> {
        self.validate()?;
        next.validate()?;
        let mut combined = Self::IDENTITY;
        for row in [0, 3] {
            for col in 0..2 {
                let value = (i64::from(self.0[row]) * i64::from(next.0[col]))
                    .checked_add(i64::from(self.0[row + 1]) * i64::from(next.0[3 + col]))
                    .ok_or(GpiError::INVALID_PARAMETER)?;
                combined.0[row + col] =
                    i32::try_from(value >> 16).map_err(|_| GpiError::INVALID_PARAMETER)?;
            }
        }
        let translation = next.convert(Point::new(self.0[6], self.0[7]))?;
        combined.0[6] = translation.x;
        combined.0[7] = translation.y;
        Ok(combined)
    }

    pub fn update(&mut self, elements: &[i32], mode: MatrixMode) -> GpiResult<()> {
        let matrix = Self::from_elements(elements)?;
        *self = match mode {
            MatrixMode::Replace => matrix,
            MatrixMode::Add => self.then(matrix)?,
            MatrixMode::Preempt => matrix.then(*self)?,
        };
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u32)]
pub enum Space {
    World = 1,
    Model,
    DefaultPage,
    Page,
    Device,
}

impl TryFrom<u32> for Space {
    type Error = GpiError;

    fn try_from(value: u32) -> GpiResult<Self> {
        match value {
            1 => Ok(Self::World),
            2 => Ok(Self::Model),
            3 => Ok(Self::DefaultPage),
            4 => Ok(Self::Page),
            5 => Ok(Self::Device),
            _ => Err(GpiError::INVALID_PARAMETER),
        }
    }
}

impl MatrixLf {
    fn unmap(self, p: Point) -> GpiResult<Point> {
        self.validate()?;
        let [a, b, _, c, d, _, tx, ty, _] = self.0.map(i128::from);
        let determinant = a * d - b * c;
        if determinant == 0 {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let x = i128::from(p.x) - tx;
        let y = i128::from(p.y) - ty;
        let solve = |n: i128| {
            i32::try_from((n << 16) / determinant).map_err(|_| GpiError::INVALID_PARAMETER)
        };
        Ok(Point::new(solve(x * d - y * c)?, solve(y * a - x * b)?))
    }
}

use crate::{Gpi, Rect};

impl Gpi<'_> {
    pub fn set_default_view(&mut self, elements: &[i32], mode: MatrixMode) -> GpiResult<()> {
        let input = MatrixLf::from_elements(elements)?;
        let previous = self.state.default_view;
        let field = self.state.device_field;
        let limits = self.state.device_limits;
        self.change_view(|s| s.default_view.update(&input.0, mode))?;
        if let Some(recorder) = self.surface.metafile_recorder() {
            if let Err(error) = recorder.set_default_view(input, mode, self.state.default_view) {
                self.state.default_view = previous;
                self.state.device_field = field;
                self.state.device_limits = limits;
                return Err(error);
            }
        }
        Ok(())
    }

    #[inline]
    pub fn default_view(&self) -> MatrixLf {
        self.state.default_view
    }
    pub fn page_viewport(&self) -> Rect {
        self.state.viewport
    }

    pub fn set_page_viewport(&mut self, r: Rect) -> GpiResult<()> {
        if r.is_empty() || self.page_size.x == 0 || self.page_size.y == 0 {
            return Err(GpiError::INVALID_PARAMETER);
        }
        self.change_view(|s| {
            s.viewport = r;
            s.phase = 0;
            Ok(())
        })
    }

    pub(super) fn world_translation_only(&self) -> bool {
        let viewport = self.state.viewport;
        [self.state.model, self.state.view, self.state.default_view].into_iter()
            .all(|matrix| matrix.0[..6] == MatrixLf::IDENTITY.0[..6])
            && i64::from(viewport.right) - i64::from(viewport.left) == i64::from(self.page_size.x)
            && i64::from(viewport.top) - i64::from(viewport.bottom) == i64::from(self.page_size.y)
    }

    pub(crate) fn viewport_convert(&self, p: Point, inverse: bool) -> GpiResult<Point> {
        let v = self.state.viewport;
        let axis = |coord: i32, low: i32, high: i32, page: i32| {
            if low == 0 && high == page {
                return Ok(coord);
            }
            let extent = i128::from(high) - i128::from(low);
            let value = if inverse {
                (i128::from(coord) - i128::from(low)) * i128::from(page) / extent
            } else {
                i128::from(coord) * extent / i128::from(page) + i128::from(low)
            };
            i32::try_from(value).map_err(|_| GpiError::INVALID_PARAMETER)
        };
        Ok(Point::new(
            axis(p.x, v.left, v.right, self.page_size.x)?,
            axis(p.y, v.bottom, v.top, self.page_size.y)?,
        ))
    }

    pub fn convert_point(&self, from: Space, to: Space, mut p: Point) -> GpiResult<Point> {
        let matrices = [
            (Space::World, self.state.model),
            (Space::Model, self.state.view),
            (Space::DefaultPage, self.state.default_view),
        ];
        if from < to {
            for (space, matrix) in matrices {
                if from <= space && space < to {
                    p = if space == Space::World && self.path.rounding_outline {
                        matrix.convert_rounded(p)?
                    } else {
                        matrix.convert(p)?
                    };
                }
            }
            if to == Space::Device {
                p = self.viewport_convert(p, false)?;
            }
        } else if from > to {
            if from == Space::Device {
                p = self.viewport_convert(p, true)?;
            }
            for (space, matrix) in matrices.into_iter().rev() {
                if to <= space && space < from {
                    p = matrix.unmap(p)?;
                }
            }
        }
        Ok(p)
    }

    /// Check every conversion before publishing the first changed point.
    pub fn convert(&self, from: Space, to: Space, points: &mut [Point]) -> GpiResult<()> {
        let count = i32::try_from(points.len()).map_err(|_| GpiError::INVALID_PARAMETER)?;
        crate::pmgre::gre_entry7_convert(
            self,
            from as u32,
            to as u32,
            points,
            count,
            0,
            crate::pmgre::CONVERT_POINTS,
        )
        .map(|_| ())
    }

    pub(crate) fn convert_points(
        &self,
        from: Space,
        to: Space,
        points: &mut [Point],
    ) -> GpiResult<()> {
        for &p in points.iter() {
            self.convert_point(from, to, p)?;
        }
        for p in points {
            *p = self.convert_point(from, to, *p)?;
        }
        Ok(())
    }
}
