use crate::HDR_FORMAT;
use crate::gpu;

/// Ein Partikel, genau wie im Shader (48 Bytes).
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Particle {
    pub pos: [f32; 2],
    pub vel: [f32; 2],
    pub color: [f32; 4],
    pub life: f32,
    pub max_life: f32,
    pub size: f32,
    pub drag: f32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Sim {
    dt: f32,
    gravity: f32,
    count: u32,
    time: f32,
}

pub const CAPACITY: usize = 32768;

/// Partikelsystem: Simulation im Compute-Shader, neue Partikel werden in
/// einen Ringpuffer geschrieben.
pub struct Particles {
    buffer: wgpu::Buffer,
    sim: wgpu::Buffer,
    update: wgpu::ComputePipeline,
    update_bg: wgpu::BindGroup,
    draw: wgpu::RenderPipeline,
    draw_bg: wgpu::BindGroup,
    cursor: usize,
    pending: Vec<Particle>,
}

impl Particles {
    pub fn new(device: &wgpu::Device, view_layout: &wgpu::BindGroupLayout) -> Self {
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("particles"),
            size: (CAPACITY * std::mem::size_of::<Particle>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sim = gpu::uniform_buffer(
            device,
            "particle-sim",
            &Sim {
                dt: 0.0,
                gravity: 0.0,
                count: CAPACITY as u32,
                time: 0.0,
            },
        );

        let update_module = gpu::shader(
            device,
            "particles-update",
            include_str!("shaders/particles_update.wgsl"),
            false,
        );
        let update_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("particles-update"),
            entries: &[
                gpu::storage_entry(0, wgpu::ShaderStages::COMPUTE, false),
                gpu::uniform_entry(1, wgpu::ShaderStages::COMPUTE),
            ],
        });
        let update_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("particles-update"),
            layout: &update_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: sim.as_entire_binding(),
                },
            ],
        });
        let update_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("particles-update"),
            bind_group_layouts: &[Some(&update_layout)],
            immediate_size: 0,
        });
        let update = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("particles-update"),
            layout: Some(&update_pl),
            module: &update_module,
            entry_point: Some("update"),
            compilation_options: Default::default(),
            cache: None,
        });

        let draw_module = gpu::shader(
            device,
            "particles-draw",
            include_str!("shaders/particles_draw.wgsl"),
            true,
        );
        let draw_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("particles-draw"),
            entries: &[gpu::storage_entry(0, wgpu::ShaderStages::VERTEX, true)],
        });
        let draw_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("particles-draw"),
            layout: &draw_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: buffer.as_entire_binding(),
            }],
        });
        let draw_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("particles-draw"),
            bind_group_layouts: &[Some(view_layout), Some(&draw_layout)],
            immediate_size: 0,
        });
        let draw = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("particles-draw"),
            layout: Some(&draw_pl),
            vertex: wgpu::VertexState {
                module: &draw_module,
                entry_point: Some("vs_draw"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &draw_module,
                entry_point: Some("fs_draw"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: HDR_FORMAT,
                    blend: Some(gpu::ADDITIVE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Particles {
            buffer,
            sim,
            update,
            update_bg,
            draw,
            draw_bg,
            cursor: 0,
            pending: Vec::new(),
        }
    }

    pub fn spawn(&mut self, p: Particle) {
        if self.pending.len() < CAPACITY {
            self.pending.push(p);
        }
    }

    /// Neue Partikel hochladen und alle einen Schritt weiterbewegen.
    pub fn update(
        &mut self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        dt: f32,
        gravity: f32,
        time: f32,
    ) {
        let size = std::mem::size_of::<Particle>();
        let mut rest = &self.pending[..];
        while !rest.is_empty() {
            let n = rest.len().min(CAPACITY - self.cursor);
            queue.write_buffer(
                &self.buffer,
                (self.cursor * size) as u64,
                bytemuck::cast_slice(&rest[..n]),
            );
            self.cursor = (self.cursor + n) % CAPACITY;
            rest = &rest[n..];
        }
        self.pending.clear();
        queue.write_buffer(
            &self.sim,
            0,
            bytemuck::bytes_of(&Sim {
                dt,
                gravity,
                count: CAPACITY as u32,
                time,
            }),
        );
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("particles"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.update);
        pass.set_bind_group(0, &self.update_bg, &[]);
        pass.dispatch_workgroups(CAPACITY.div_ceil(64) as u32, 1, 1);
    }

    pub fn draw<'a>(&'a self, pass: &mut wgpu::RenderPass<'a>, view_bg: &'a wgpu::BindGroup) {
        pass.set_pipeline(&self.draw);
        pass.set_bind_group(0, view_bg, &[]);
        pass.set_bind_group(1, &self.draw_bg, &[]);
        pass.draw(0..6, 0..CAPACITY as u32);
    }
}
