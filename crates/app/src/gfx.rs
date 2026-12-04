//! Window graphics: wgpu surface, renderer and egui.

use std::sync::Arc;

use anyhow::{Context, Result};
use winit::window::Window;

pub struct Gfx {
    pub surface: wgpu::Surface<'static>,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub config: wgpu::SurfaceConfiguration,
    pub renderer: cam_render::Renderer,
    pub egui: egui_wgpu::Renderer,
    pub adapter_name: String,
    /// The surface can be copied from (needed for video recording).
    pub can_capture: bool,
}

impl Gfx {
    pub fn new(window: Arc<Window>) -> Result<Gfx> {
        let size = window.inner_size();
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let surface = instance
            .create_surface(window.clone())
            .context("cannot create window surface")?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            ..Default::default()
        }))
        .context("no suitable GPU found")?;
        let adapter_name = adapter.get_info().name;
        tracing::info!("GPU: {adapter_name} ({:?})", adapter.get_info().backend);
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("cam-instrument"),
            ..Default::default()
        }))
        .context("cannot open GPU device")?;

        let caps = surface.get_capabilities(&adapter);
        let mut config = surface
            .get_default_config(&adapter, size.width.max(1), size.height.max(1))
            .context("surface is not supported")?;
        // Create the surface without sRGB encoding (egui expects that) and
        // allow an sRGB view for the scene, which renders in linear space.
        let base = caps
            .formats
            .iter()
            .copied()
            .find(|f| f.is_srgb())
            .unwrap_or(config.format);
        config.format = base.remove_srgb_suffix();
        config.view_formats = vec![base.add_srgb_suffix()];
        // Lowest latency: mailbox, otherwise vsync.
        config.present_mode = if caps.present_modes.contains(&wgpu::PresentMode::Mailbox) {
            wgpu::PresentMode::Mailbox
        } else {
            wgpu::PresentMode::AutoVsync
        };
        config.desired_maximum_frame_latency = 1;
        let can_capture = caps.usages.contains(wgpu::TextureUsages::COPY_SRC);
        surface.configure(&device, &config);

        let renderer = cam_render::Renderer::new(
            &device,
            config.format.add_srgb_suffix(),
            config.width,
            config.height,
        );
        let egui = egui_wgpu::Renderer::new(
            &device,
            config.format,
            egui_wgpu::RendererOptions::default(),
        );
        Ok(Gfx {
            surface,
            device,
            queue,
            config,
            renderer,
            egui,
            adapter_name,
            can_capture,
        })
    }

    /// Allows copying rendered frames from the surface (video recording).
    pub fn set_capture(&mut self, on: bool) -> bool {
        if on && !self.can_capture {
            return false;
        }
        let usage = if on {
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC
        } else {
            wgpu::TextureUsages::RENDER_ATTACHMENT
        };
        if self.config.usage != usage {
            self.config.usage = usage;
            self.surface.configure(&self.device, &self.config);
        }
        true
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(&self.device, &self.config);
        self.renderer.resize(&self.device, width, height);
    }

    /// Views of a surface frame: (scene in sRGB, egui linear).
    pub fn views(&self, frame: &wgpu::SurfaceTexture) -> (wgpu::TextureView, wgpu::TextureView) {
        let scene = frame.texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(self.config.format.add_srgb_suffix()),
            ..Default::default()
        });
        let ui = frame.texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(self.config.format),
            ..Default::default()
        });
        (scene, ui)
    }

    /// Next surface frame, reconfigures the surface when needed.
    pub fn acquire(&mut self) -> Option<wgpu::SurfaceTexture> {
        match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t) => Some(t),
            wgpu::CurrentSurfaceTexture::Suboptimal(t) => {
                self.surface.configure(&self.device, &self.config);
                Some(t)
            }
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.device, &self.config);
                None
            }
            _ => None,
        }
    }
}
