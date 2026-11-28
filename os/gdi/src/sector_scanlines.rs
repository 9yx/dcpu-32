use crate::{Point, Rect};
use core::ops::Range;

pub(super) struct ProjectedSector {
    bounds: Rect,
    center: Point,
    near_center: bool,
    upper: Sweep,
    edges: [ProjectedEdge; 2],
}

struct ProjectedEdge {
    x: i32,
    width: i32,
}

#[derive(Clone, Copy)]
enum Sweep {
    LowerToUpper,
    LowerShort,
    UpperToLower,
    UpperLong,
    UpperShort,
    LowerToUpperReversed,
    LowerLong,
    UpperToLowerReversed,
}

impl Sweep {
    fn new(start_upper: bool, end_upper: bool, reversed: bool) -> Self {
        match (start_upper, end_upper, reversed) {
            (true, true, false) => Self::UpperLong,
            (true, true, true) => Self::UpperShort,
            (false, false, false) => Self::LowerLong,
            (false, false, true) => Self::LowerShort,
            (true, false, false) => Self::UpperToLower,
            (true, false, true) => Self::UpperToLowerReversed,
            (false, true, false) => Self::LowerToUpper,
            (false, true, true) => Self::LowerToUpperReversed,
        }
    }

    fn reflected(self) -> Self {
        match self {
            Self::UpperLong => Self::LowerLong,
            Self::UpperShort => Self::LowerShort,
            Self::LowerLong => Self::UpperLong,
            Self::LowerShort => Self::UpperShort,
            other => other,
        }
    }
}

impl ProjectedSector {
    pub(super) fn new(
        bounds: Rect,
        center: Point,
        (start, end): (Point, Point),
        (width, height): (u32, u32),
    ) -> Option<Self> {
        // The OEM scan converter clips and wraps its intermediate device
        // words. Larger device coordinates use the native wide path.
        for value in [
            bounds.left,
            bounds.top,
            bounds.right,
            bounds.bottom,
            start.x,
            start.y,
            end.x,
            end.y,
        ] {
            i16::try_from(value).ok()?;
        }
        let width = i32::from(i16::try_from(width).ok()?);
        let height = i32::from(i16::try_from(height).ok()?);
        let depth = center.y - bounds.top;
        if depth < 0 || i16::try_from(depth).is_err() {
            return None;
        }
        let project = |point: Point| {
            let upper = point.y <= center.y;
            let (x, y) = if upper {
                (point.x, point.y)
            } else {
                (
                    device_word(2 * center.x - point.x),
                    device_word(2 * center.y - point.y),
                )
            };
            let dx = device_word(x - center.x);
            let delta = device_word(y - center.y);
            let displacement = if y == center.y {
                if x < center.x {
                    i32::from(i16::MIN)
                } else {
                    i32::from(i16::MAX)
                }
            } else {
                mul_div(dx, device_word(bounds.top - y), delta)
            };
            let projected = if x > 0 {
                displacement.min(i32::from(i16::MAX) - x)
            } else {
                displacement.max(i32::from(i16::MIN) - x)
            };
            (device_word(x + projected), upper)
        };
        let (first, start_upper) = project(start);
        let (last, end_upper) = project(end);
        let edges = [first.min(last), first.max(last)].map(|x| {
            let slope = mul_div(height, device_word(x - center.x), -depth);
            // The signed absolute value leaves i16::MIN negative after a
            // saturated negative projection. Keep that device behavior.
            let slope = device_word(slope.abs()).min(0x7bff);
            ProjectedEdge {
                x,
                width: device_word(width + slope),
            }
        });
        Some(Self {
            bounds,
            center,
            near_center: height < 4,
            upper: Sweep::new(start_upper, end_upper, first > last),
            edges,
        })
    }

    fn edges_at(&self, y: i32) -> ([Range<i32>; 2], bool) {
        let upper = y - self.bounds.top;
        let lower = self.bounds.bottom - 1 - y;
        let offset = upper.min(lower);
        let mirrored = upper > lower;
        let depth = self.center.y - self.bounds.top;
        let step = offset.min(depth - 1);
        let center_x = self.center.x;
        let middle = if mirrored {
            upper - lower <= 2
        } else {
            offset == (self.bounds.bottom - self.bounds.top - 1) / 2
        };
        let edges = self.edges.each_ref().map(|edge| {
            let dx = i64::from(center_x - edge.x);
            let x = if depth == 0 {
                // No edge crosses the upper half of a one- or two-row box.
                0
            } else {
                edge.x + (dx * i64::from(step) / i64::from(depth)) as i32
            };
            let near = edge.width / 2;
            let far = edge.width - near;
            let mut span = if mirrored {
                let x = 2 * center_x - x;
                device_word(x - near)..device_word(x + far)
            } else {
                device_word(x.max(device_word(i32::from(i16::MIN) + near)) - near)
                    ..device_word(x.min(device_word(i32::from(i16::MAX) - far)) + far)
            };
            if self.near_center && middle {
                span.start = span.start.min(center_x);
                span.end = span.end.max(center_x);
            }
            span
        });
        (edges, mirrored)
    }

    pub(super) fn for_each_run(
        &self,
        y: i32,
        (outside, inside): (Range<i32>, Range<i32>),
        pie: bool,
        mut paint: impl FnMut(bool, Range<i32>),
    ) {
        if outside.is_empty() {
            return;
        }
        let ([left, right], mirrored) = self.edges_at(y);
        let (first, second) = if mirrored {
            (left, right)
        } else {
            (right, left)
        };
        let (l, r) = (outside.start, outside.end);
        let (il, ir) = (inside.start, inside.end);
        let (lo1, hi1) = (first.start, first.end);
        let (lo2, hi2) = (second.start, second.end);
        let sweep = if mirrored {
            self.upper.reflected()
        } else {
            self.upper
        };
        let mut emit = |fill, runs: &mut [Range<i32>]| {
            order_runs(runs);
            for run in runs {
                if run.start < run.end {
                    paint(fill, run.clone());
                }
            }
        };

        // Each output group is ordered and merged independently before the
        // raster operation. In particular the radius and contour need not
        // belong to the same group.
        match sweep {
            Sweep::LowerToUpper => {
                let start = l.max(lo1.max(lo2));
                let end = hi1.max(hi2);
                if pie {
                    emit(true, &mut [il.max(end)..ir]);
                    emit(false, &mut [start..ir.min(end)]);
                }
                emit(false, &mut [start..il, ir.max(lo1)..r]);
            }
            Sweep::LowerShort => {
                if pie {
                    emit(false, &mut [il.max(lo1)..ir.min(hi2)]);
                }
            }
            Sweep::UpperToLower => {
                let end = r.min(hi1.min(hi2));
                if pie {
                    emit(true, &mut [il..ir.min(lo1.min(lo2))]);
                }
                emit(false, &mut [l..il.min(hi2), ir..end]);
                if pie {
                    emit(false, &mut [il.max(lo1.min(lo2))..end]);
                }
            }
            Sweep::UpperLong => {
                if pie {
                    emit(true, &mut [il..ir.min(lo2), il.max(hi1)..ir]);
                    emit(
                        false,
                        &mut [
                            il.max(lo2)..ir.min(hi1.min(hi2)),
                            il.max(lo1.max(lo2))..ir.min(hi1),
                        ],
                    );
                }
                emit(
                    false,
                    &mut [
                        l..il.min(hi2),
                        l.max(lo1)..il,
                        ir..r.min(hi2),
                        ir.max(lo1)..r,
                    ],
                );
            }
            Sweep::UpperShort => {
                if pie {
                    emit(true, &mut [il.max(hi2)..ir.min(lo1)]);
                    emit(
                        false,
                        &mut [
                            ir.min(il.max(lo2))..ir.min(hi1.min(hi2)),
                            il.max(lo1.max(lo2))..ir.min(hi1),
                        ],
                    );
                }
                emit(
                    false,
                    &mut [l.max(lo2)..il.min(hi1), ir.max(lo2)..r.min(hi1)],
                );
            }
            Sweep::LowerToUpperReversed => {
                let end = hi1.min(hi2);
                if pie {
                    emit(true, &mut [il.max(end)..ir]);
                }
                emit(false, &mut [l.max(lo2)..il.max(lo2), ir.max(lo2)..r]);
                if pie {
                    emit(false, &mut [il.max(lo1.min(lo2))..ir.min(end)]);
                }
            }
            Sweep::LowerLong => {
                if pie {
                    emit(true, &mut [il..ir.min(lo1), il.max(hi2)..ir]);
                    emit(false, &mut [l..il, l.max(lo1)..r.min(hi2), ir..r]);
                } else {
                    emit(false, &mut [l..il, ir..r]);
                }
            }
            Sweep::UpperToLowerReversed => {
                if pie {
                    emit(true, &mut [il..ir.min(lo1.max(lo2))]);
                }
                emit(false, &mut [l..il.min(hi1), ir..r.min(hi1)]);
                if pie {
                    emit(false, &mut [il.max(lo1.max(lo2))..ir.min(hi1.max(hi2))]);
                }
            }
        }
    }
}

fn device_word(value: i32) -> i32 {
    i32::from(value as i16)
}

fn mul_div(first: i32, second: i32, denominator: i32) -> i32 {
    let product = i64::from(first) * i64::from(second);
    let divisor = i64::from(denominator).abs();
    let negative = (product < 0) != (denominator < 0);
    let limit = if negative { 32768 } else { 32767 };
    let rounded = if divisor == 0 {
        limit
    } else {
        (product.abs() + divisor / 2) / divisor
    };
    let magnitude = rounded.min(limit) as i32;
    if negative {
        -magnitude
    } else {
        magnitude
    }
}

fn order_runs(runs: &mut [Range<i32>]) {
    // The scanline writer extends coverage forward in emission order.
    // A run that starts behind the previous end cannot backfill a gap.
    let mut previous_end = i32::MIN;
    for run in runs {
        run.start = run.start.max(previous_end);
        if run.start < run.end {
            previous_end = run.end;
        }
    }
}
