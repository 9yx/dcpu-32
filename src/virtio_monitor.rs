//! SDL3 presentation of the guest's published VirtIO-GPU scanout.
use dcpu32::virtio_gpu::{Gpu, HEIGHT, WIDTH};
use sdl3::{
    event::Event,
    pixels::{Color, PixelFormat},
    rect::Rect,
    render::{create_renderer, BlendMode, ScaleMode, Texture, TextureCreator, WindowCanvas},
    video::WindowContext,
};
use std::{
    io,
    time::{Duration, Instant},
};

pub fn open_canvas() -> Result<WindowCanvas, String> {
    let sdl = sdl3::init().map_err(|e| e.to_string())?;
    let video = sdl.video().map_err(|e| e.to_string())?;
    let window = video
        .window("DCPU-32 · VirtIO-GPU", WIDTH / 2, HEIGHT / 2)
        .position_centered()
        .resizable()
        .high_pixel_density()
        .build()
        .map_err(|e| e.to_string())?;
    let mut canvas = create_renderer(window, None).map_err(|e| e.to_string())?;
    canvas
        .set_logical_size(
            WIDTH,
            HEIGHT,
            sdl3::sys::render::SDL_LOGICAL_PRESENTATION_LETTERBOX,
        )
        .map_err(|e| e.to_string())?;
    canvas.set_draw_color(Color::BLACK);
    Ok(canvas)
}

pub struct Monitor<'a> {
    canvas: WindowCanvas,
    creator: &'a TextureCreator<WindowContext>,
    texture: Option<Texture<'a>>,
    exposed: bool,
    size: (u32, u32),
    next_frame: Instant,
}

impl<'a> Monitor<'a> {
    pub fn new((canvas, creator): (WindowCanvas, &'a TextureCreator<WindowContext>)) -> Self {
        Self {
            canvas,
            creator,
            texture: None,
            exposed: true,
            size: (WIDTH, HEIGHT),
            next_frame: Instant::now(),
        }
    }

    pub fn window(&self) -> &sdl3::video::Window { self.canvas.window() }

    pub fn event(&mut self, event: &Event) {
        self.exposed |= super::monitors::exposes(event, self.canvas.window().id());
        if matches!(event, Event::RenderDeviceReset { .. }) {
            self.texture = None;
            self.exposed = true;
        }
    }

    pub fn update(&mut self, gpu: &mut Gpu, force: bool) -> io::Result<()> {
        let now = Instant::now();
        if !force && !self.exposed && now < self.next_frame {
            return Ok(());
        }
        let size = gpu.scanout_size().unwrap_or((WIDTH, HEIGHT));
        if self.size != size {
            // Hercules uses non-square pels on a 4:3 monitor.
            let (width, height) = if size == (720, 348) { (640, 480) } else { size };
            self.canvas.set_logical_size(
                width, height, sdl3::sys::render::SDL_LOGICAL_PRESENTATION_LETTERBOX,
            ).map_err(io::Error::other)?;
            self.size = size;
            self.exposed = true;
        }
        let damage = gpu.take_damage();
        if self.texture.is_none() {
            let mut texture = self
                .creator
                .create_texture_streaming(PixelFormat::BGRA32, WIDTH, HEIGHT)
                .map_err(io::Error::other)?;
            texture.set_blend_mode(BlendMode::None);
            texture.set_scale_mode(ScaleMode::Nearest);
            texture
                .update(None, gpu.screen(), WIDTH as usize * 4)
                .map_err(io::Error::other)?;
            self.texture = Some(texture);
        } else if let Some(r) = damage {
            let pitch = WIDTH as usize * 4;
            let start = r.y as usize * pitch + r.x as usize * 4;
            self.texture
                .as_mut()
                .unwrap()
                .update(
                    Rect::new(r.x as i32, r.y as i32, r.width, r.height),
                    &gpu.screen()[start..],
                    pitch,
                )
                .map_err(io::Error::other)?;
        } else if !self.exposed && !force {
            return Ok(());
        }
        self.canvas.clear();
        self.canvas
            .copy(self.texture.as_ref().unwrap(), Rect::new(0, 0, size.0, size.1), None)
            .map_err(io::Error::other)?;
        if !self.canvas.present() {
            return Err(io::Error::other(sdl3::get_error()));
        }
        self.exposed = false;
        self.next_frame = now + Duration::from_secs_f64(1.0 / 60.0);
        Ok(())
    }
}
