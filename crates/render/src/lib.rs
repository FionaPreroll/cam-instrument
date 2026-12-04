//! GPU rendering with wgpu: camera image, strings, hand skeleton, particles and
//! bloom, all in one HDR target and finally output with tone mapping.

mod bloom;
mod gpu;
mod particles;
mod renderer;
mod scene;
pub mod theme;

pub use renderer::{Renderer, ViewTransform};
pub use scene::{HandVisual, Scene, StringVisual, string_points};
pub use theme::{Rgb, Theme};

/// Format of the internal HDR target.
pub const HDR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
