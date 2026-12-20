//! Windows platform surface: winit window + softbuffer CPU frame buffer.

use rr_core::{Result, RrError};
use softbuffer::{Context, Surface};
use std::num::NonZeroU32;
use std::sync::Arc;
use winit::window::Window;

/// Writable XRGB8 pixel buffer for one frame, with the origin at the top-left corner.
#[derive(Debug)]
pub struct Pixels<'a> {
    pub width: u32,
    pub height: u32,
    pub data: &'a mut [u32],
}

impl Pixels<'_> {
    /// Borrow as a render-layer pixel target for `rr-render` rasterization.
    pub fn as_target(&mut self) -> rr_render::PixelTarget<'_> {
        rr_render::PixelTarget::new(self.width, self.height, self.data)
    }

    /// Safely write a single pixel; out-of-bounds writes are silently ignored to avoid panics in the hot path.
    pub fn put(&mut self, x: i32, y: i32, color: u32) {
        if x < 0 || y < 0 {
            return;
        }
        let (x, y) = (x as usize, y as usize);
        if x >= self.width as usize || y >= self.height as usize {
            return;
        }
        let index = y * self.width as usize + x;
        if let Some(slot) = self.data.get_mut(index) {
            *slot = color;
        }
    }
}

/// Wraps a winit window and softbuffer surface, handling resize and present.
pub struct WindowsSurface {
    context: Context<Arc<Window>>,
    surface: Surface<Arc<Window>, Arc<Window>>,
    width: u32,
    height: u32,
}

impl WindowsSurface {
    pub fn new(window: Arc<Window>) -> Result<Self> {
        let size = window.inner_size();
        let context = Context::new(window.clone()).map_err(|error| {
            RrError::Platform(format!("Failed to create softbuffer context: {error}"))
        })?;
        let surface = Surface::new(&context, window.clone()).map_err(|error| {
            RrError::Platform(format!("Failed to create softbuffer surface: {error}"))
        })?;
        Ok(Self {
            context,
            surface,
            width: size.width.max(1),
            height: size.height.max(1),
        })
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        self.width = width.max(1);
        self.height = height.max(1);
        let width = NonZeroU32::new(self.width).expect("width was clamped to non-zero");
        let height = NonZeroU32::new(self.height).expect("height was clamped to non-zero");
        self.surface
            .resize(width, height)
            .map_err(|error| RrError::Platform(format!("Failed to resize surface: {error}")))
    }

    /// Draw into the writable pixel buffer, then present it.
    pub fn draw(&mut self, f: impl FnOnce(&mut Pixels<'_>)) -> Result<()> {
        let mut buffer = self.surface.buffer_mut().map_err(|error| {
            RrError::Platform(format!("Failed to acquire frame buffer: {error}"))
        })?;
        {
            let mut pixels = Pixels {
                width: self.width,
                height: self.height,
                data: &mut buffer,
            };
            f(&mut pixels);
        }
        buffer
            .present()
            .map_err(|error| RrError::Platform(format!("Failed to present frame buffer: {error}")))
    }

    /// Keep a reference to the context to make the platform resource lifetime explicit.
    pub fn context(&self) -> &Context<Arc<Window>> {
        &self.context
    }
}
