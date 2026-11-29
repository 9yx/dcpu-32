//! Optional SDL3 presentation adapter for the DCPU-32 VT510 model.
#![forbid(unsafe_code)]
#[cfg(feature = "sdl3")]
mod keyboard;
#[cfg(feature = "sdl3")]
mod render;
#[cfg(feature = "sdl3")]
mod window;
#[cfg(feature = "sdl3")]
pub use window::Window;
