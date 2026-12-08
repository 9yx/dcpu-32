use vello_cpu::{
    color::{palette::css, PremulRgba8},
    kurbo::{Affine, BezPath, Rect},
    peniko::{Fill, ImageQuality, ImageSampler},
    Image, ImageSource, Pixmap, RenderContext, Resources,
};

/// Reusable Vello scratch storage for device-pel coverage, independent of the target format.
pub(crate) struct Coverage {
    context: RenderContext,
    pixmap: Pixmap,
    resources: Resources,
    solid_scanline: bool,
}

impl Coverage {
    pub(crate) fn new() -> Self {
        Self {
            context: RenderContext::new(1, 1),
            pixmap: Pixmap::new(1, 1),
            resources: Resources::new(),
            solid_scanline: false,
        }
    }

    pub(crate) fn render(
        &mut self, path: &BezPath, origin: [i32; 2], size: [u16; 2], fill: Fill,
    ) -> &Pixmap {
        self.begin(origin, size);
        self.context.set_fill_rule(fill);
        self.context.fill_path(path);
        self.finish()
    }

    pub(crate) fn render_rectangles(
        &mut self, rects: impl Iterator<Item = Rect>, origin: [i32; 2], size: [u16; 2],
    ) -> &Pixmap {
        self.begin(origin, size);
        for rect in rects {
            self.context.fill_rect(&rect);
        }
        self.finish()
    }

    /// Full coverage at local integer coordinates is reusable for shorter spans.
    pub(crate) fn solid_scanline(&mut self, width: u16) -> &[PremulRgba8] {
        if !self.solid_scanline || self.pixmap.width() < width {
            self.render_rectangles(
                core::iter::once(Rect::new(0.0, 0.0, f64::from(width), 1.0)),
                [0, 0], [width, 1],
            );
            self.solid_scanline = true;
        }
        &self.pixmap.data()[..usize::from(width)]
    }

    /// Axis-aligned device rectangles have separable coverage. Both axes start
    /// at zero in the tile, so one scanline covers both projections.
    pub(crate) fn visit_device_rectangle(
        &mut self, bounds: crate::Rect, mut visit: impl FnMut(crate::Rect),
    ) {
        const LIMIT: i32 = 4096;
        // Keep the original bottom-up row order when splitting a wide row.
        let band_height = if bounds.width() > LIMIT { 1 } else { LIMIT };
        for bottom in (bounds.bottom..bounds.top).step_by(band_height as usize) {
            let top = bottom.saturating_add(band_height).min(bounds.top);
            for left in (bounds.left..bounds.right).step_by(LIMIT as usize) {
                let right = left.saturating_add(LIMIT).min(bounds.right);
                let width = right - left;
                let height = top - bottom;
                let size = width.max(height) as u16;
                let row = self.solid_scanline(size);
                let span = |pixels: &[PremulRgba8]| {
                    let start = pixels.iter().position(|p| p.a != 0)?;
                    let end = pixels.iter().rposition(|p| p.a != 0)? + 1;
                    Some((start as i32, end as i32))
                };
                if let (Some((x0, x1)), Some((y0, y1))) =
                    (span(&row[..width as usize]), span(&row[..height as usize]))
                {
                    visit(crate::Rect::new(left + x0, bottom + y0, left + x1, bottom + y1));
                }
            }
        }
    }

    pub(crate) fn render_bitmap_mask(
        &mut self, ink: impl Iterator<Item = Rect>, paper: impl Iterator<Item = Rect>,
        origin: [i32; 2], size: [u16; 2],
    ) -> &Pixmap {
        self.begin(origin, size);
        for rect in ink {
            self.context.fill_rect(&rect);
        }
        self.context.set_paint(css::BLACK);
        for rect in paper {
            self.context.fill_rect(&rect);
        }
        self.finish()
    }

    pub(crate) fn render_rgb_image(
        &mut self, size: [u16; 2], pels: impl Iterator<Item = Option<crate::Rgb>>,
    ) -> &Pixmap {
        let [width, height] = size;
        let mut source = Pixmap::new(width, height);
        for (pixel, color) in source.data_mut().iter_mut().zip(pels) {
            if let Some(color) = color {
                *pixel = PremulRgba8 { r: color.red, g: color.green, b: color.blue, a: 255 };
            }
        }
        self.begin([0, 0], size);
        self.context.set_paint(Image {
            image: ImageSource::Pixmap(alloc::sync::Arc::new(source)),
            sampler: ImageSampler::default().with_quality(ImageQuality::Low),
        });
        self.context.fill_rect(&Rect::new(0.0, 0.0, f64::from(width), f64::from(height)));
        self.finish()
    }

    fn begin(&mut self, origin: [i32; 2], size: [u16; 2]) {
        self.solid_scanline = false;
        let [width, height] = size;
        self.context.reset_and_resize(width, height);
        self.pixmap.resize(width, height);
        self.context.set_paint(css::WHITE);
        self.context.set_transform(Affine::translate((-f64::from(origin[0]), -f64::from(origin[1]))));
    }

    fn finish(&mut self) -> &Pixmap {
        self.context.flush();
        self.context.render(&mut self.pixmap, &mut self.resources);
        &self.pixmap
    }
}
