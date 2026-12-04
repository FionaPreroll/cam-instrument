//! GPU-Darstellung mit wgpu: Kamerabild, Saiten, Handskelett, Partikel und
//! Bloom, alles in einem HDR-Ziel und am Ende per Tonemapping ausgegeben.

mod bloom;
mod gpu;
mod particles;
mod renderer;
mod scene;
pub mod theme;

pub use renderer::{Renderer, ViewTransform};
pub use scene::{HandVisual, Scene, StringVisual, string_points};
pub use theme::{Rgb, Theme};

/// Format des internen HDR-Ziels.
pub const HDR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
