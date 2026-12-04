//! Fenster-Grafik: wgpu-Oberfläche, Renderer und egui.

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
}

impl Gfx {
    pub fn new(window: Arc<Window>) -> Result<Gfx> {
        let size = window.inner_size();
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let surface = instance
            .create_surface(window.clone())
            .context("Fensteroberfläche kann nicht angelegt werden")?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            ..Default::default()
        }))
        .context("keine passende GPU gefunden")?;
        let adapter_name = adapter.get_info().name;
        tracing::info!("GPU: {adapter_name} ({:?})", adapter.get_info().backend);
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("cam-instrument"),
            ..Default::default()
        }))
        .context("GPU-Gerät kann nicht geöffnet werden")?;

        let caps = surface.get_capabilities(&adapter);
        let mut config = surface
            .get_default_config(&adapter, size.width.max(1), size.height.max(1))
            .context("Oberfläche wird nicht unterstützt")?;
        // Die Oberfläche ohne sRGB-Kodierung anlegen (egui erwartet das) und
        // eine sRGB-Sicht für die Szene erlauben, die linear rendert.
        let base = caps
            .formats
            .iter()
            .copied()
            .find(|f| f.is_srgb())
            .unwrap_or(config.format);
        config.format = base.remove_srgb_suffix();
        config.view_formats = vec![base.add_srgb_suffix()];
        // Möglichst wenig Latenz: Mailbox, sonst VSync.
        config.present_mode = if caps.present_modes.contains(&wgpu::PresentMode::Mailbox) {
            wgpu::PresentMode::Mailbox
        } else {
            wgpu::PresentMode::AutoVsync
        };
        config.desired_maximum_frame_latency = 1;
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
        })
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

    /// Sichten auf ein Bild der Oberfläche: (Szene in sRGB, egui linear).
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

    /// Nächstes Bild der Oberfläche, konfiguriert bei Bedarf neu.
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
