use crate::HDR_FORMAT;
use crate::gpu;

#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct BloomParams {
    pub threshold: f32,
    pub knee: f32,
    pub intensity: f32,
    pub radius: f32,
}

/// Bloom über eine Kette halbierter Texturen.
pub struct Bloom {
    layout: wgpu::BindGroupLayout,
    prefilter: wgpu::RenderPipeline,
    down: wgpu::RenderPipeline,
    up: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    params: wgpu::Buffer,
    mips: Vec<(wgpu::Texture, wgpu::TextureView)>,
}

impl Bloom {
    pub fn new(device: &wgpu::Device, width: u32, height: u32) -> Self {
        let module = gpu::shader(device, "bloom", include_str!("shaders/bloom.wgsl"), false);
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bloom"),
            entries: &[
                gpu::texture_entry(0),
                gpu::sampler_entry(1),
                gpu::uniform_entry(2, wgpu::ShaderStages::FRAGMENT),
            ],
        });
        let prefilter = gpu::fullscreen_pipeline(
            device,
            "bloom-prefilter",
            &module,
            "fs_prefilter",
            &layout,
            HDR_FORMAT,
            None,
        );
        let down = gpu::fullscreen_pipeline(
            device,
            "bloom-down",
            &module,
            "fs_down",
            &layout,
            HDR_FORMAT,
            None,
        );
        let up = gpu::fullscreen_pipeline(
            device,
            "bloom-up",
            &module,
            "fs_up",
            &layout,
            HDR_FORMAT,
            Some(gpu::ADDITIVE),
        );
        let params = gpu::uniform_buffer(
            device,
            "bloom-params",
            &BloomParams {
                threshold: 1.0,
                knee: 0.5,
                intensity: 1.0,
                radius: 1.0,
            },
        );
        let mut b = Bloom {
            layout,
            prefilter,
            down,
            up,
            sampler: gpu::linear_sampler(device),
            params,
            mips: Vec::new(),
        };
        b.resize(device, width, height);
        b
    }

    pub fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        self.mips.clear();
        let (mut w, mut h) = ((width / 2).max(1), (height / 2).max(1));
        for i in 0..6 {
            self.mips.push(gpu::render_texture(
                device,
                &format!("bloom-mip{i}"),
                w,
                h,
                HDR_FORMAT,
            ));
            if w <= 8 || h <= 8 {
                break;
            }
            w = (w / 2).max(1);
            h = (h / 2).max(1);
        }
    }

    fn bind(&self, device: &wgpu::Device, src: &wgpu::TextureView) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("bloom"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(src),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.params.as_entire_binding(),
                },
            ],
        })
    }

    /// Berechnet den Bloom aus `hdr` und liefert das Ergebnis.
    pub fn run(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        hdr: &wgpu::TextureView,
        params: BloomParams,
    ) -> &wgpu::TextureView {
        queue.write_buffer(&self.params, 0, bytemuck::bytes_of(&params));
        let black = Some(wgpu::Color::BLACK);
        {
            let bg = self.bind(device, hdr);
            let mut p = gpu::pass(encoder, "bloom-prefilter", &self.mips[0].1, black);
            p.set_pipeline(&self.prefilter);
            p.set_bind_group(0, &bg, &[]);
            p.draw(0..3, 0..1);
        }
        for i in 1..self.mips.len() {
            let bg = self.bind(device, &self.mips[i - 1].1);
            let mut p = gpu::pass(encoder, "bloom-down", &self.mips[i].1, black);
            p.set_pipeline(&self.down);
            p.set_bind_group(0, &bg, &[]);
            p.draw(0..3, 0..1);
        }
        for i in (1..self.mips.len()).rev() {
            let bg = self.bind(device, &self.mips[i].1);
            let mut p = gpu::pass(encoder, "bloom-up", &self.mips[i - 1].1, None);
            p.set_pipeline(&self.up);
            p.set_bind_group(0, &bg, &[]);
            p.draw(0..3, 0..1);
        }
        &self.mips[0].1
    }
}
