use cam_core::{CameraFrame, Handedness, lm};
use glam::Vec2;

use crate::HDR_FORMAT;
use crate::bloom::{Bloom, BloomParams};
use crate::gpu;
use crate::particles::{Particle, Particles};
use crate::scene::{Scene, string_points};
use crate::theme::{Rgb, Theme};

#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct ViewUniform {
    scale: [f32; 2],
    offset: [f32; 2],
    aspect: f32,
    time: f32,
    mirror: f32,
    px: f32,
    resolution: [f32; 2],
    _pad: [f32; 2],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct BackgroundUniform {
    color: [f32; 4],
    tint: [f32; 4],
    params: [f32; 4],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct CompositeUniform {
    bloom_intensity: f32,
    exposure: f32,
    srgb_output: f32,
    vignette: f32,
}

/// Eine Linie oder ein Punkt (p0 == p1) für den Linien-Shader.
#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct LineInst {
    p0: [f32; 2],
    p1: [f32; 2],
    color: [f32; 4],
    width: [f32; 4],
}

/// Abbildung vom Aspekt-Raum auf das Fenster: das Kamerabild wird komplett
/// und unverzerrt eingepasst (Letterbox).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewTransform {
    pub scale: Vec2,
    pub aspect: f32,
    pub window: Vec2,
}

impl ViewTransform {
    pub fn new(cam_aspect: f32, width: u32, height: u32) -> Self {
        let cam_aspect = cam_aspect.max(0.1);
        let win_aspect = width.max(1) as f32 / height.max(1) as f32;
        let scale = if win_aspect > cam_aspect {
            Vec2::new(cam_aspect / win_aspect, 1.0)
        } else {
            Vec2::new(1.0, win_aspect / cam_aspect)
        };
        ViewTransform {
            scale,
            aspect: cam_aspect,
            window: Vec2::new(width.max(1) as f32, height.max(1) as f32),
        }
    }

    pub fn to_ndc(&self, p: Vec2) -> Vec2 {
        Vec2::new(
            ((p.x / self.aspect) * 2.0 - 1.0) * self.scale.x,
            (1.0 - p.y * 2.0) * self.scale.y,
        )
    }

    /// Aspekt-Raum → Fensterpixel (Ursprung oben links).
    pub fn to_pixels(&self, p: Vec2) -> Vec2 {
        let n = self.to_ndc(p);
        Vec2::new(
            (n.x + 1.0) * 0.5 * self.window.x,
            (1.0 - n.y) * 0.5 * self.window.y,
        )
    }

    /// Fensterpixel → Aspekt-Raum.
    pub fn from_pixels(&self, px: Vec2) -> Vec2 {
        let n = Vec2::new(
            px.x / self.window.x * 2.0 - 1.0,
            1.0 - px.y / self.window.y * 2.0,
        );
        Vec2::new(
            (n.x / self.scale.x + 1.0) * 0.5 * self.aspect,
            (1.0 - n.y / self.scale.y) * 0.5,
        )
    }

    /// Größe eines Fensterpixels im Aspekt-Raum.
    pub fn pixel_size(&self) -> f32 {
        1.0 / (self.window.y * self.scale.y * 0.5) * 0.5
    }
}

pub struct Renderer {
    output_format: wgpu::TextureFormat,
    width: u32,
    height: u32,
    view_buf: wgpu::Buffer,
    view_layout: wgpu::BindGroupLayout,
    view_bg: wgpu::BindGroup,
    sampler: wgpu::Sampler,
    // Hintergrund
    bg_pipeline: wgpu::RenderPipeline,
    bg_layout: wgpu::BindGroupLayout,
    bg_uniform: wgpu::Buffer,
    bg_group: wgpu::BindGroup,
    camera: Option<(wgpu::Texture, u32, u32)>,
    camera_aspect: f32,
    // Linien
    line_pipeline: wgpu::RenderPipeline,
    line_buf: wgpu::Buffer,
    line_capacity: usize,
    lines: Vec<LineInst>,
    // Effekte
    particles: Particles,
    bloom: Bloom,
    composite_pipeline: wgpu::RenderPipeline,
    composite_layout: wgpu::BindGroupLayout,
    composite_uniform: wgpu::Buffer,
    hdr: (wgpu::Texture, wgpu::TextureView),
    /// Spiegelung des Kamerabilds (Selfie-Ansicht).
    pub mirror: bool,
    /// Bloom an/aus (zusätzlich zur Stärke im Farbschema).
    pub bloom_enabled: bool,
    /// Faktor auf die Anzahl der Partikel (0 = aus).
    pub particle_amount: f32,
}

impl Renderer {
    pub fn new(
        device: &wgpu::Device,
        output_format: wgpu::TextureFormat,
        width: u32,
        height: u32,
    ) -> Self {
        let view_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("view"),
            entries: &[gpu::uniform_entry(
                0,
                wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
            )],
        });
        let view_buf = gpu::uniform_buffer(
            device,
            "view",
            &ViewUniform {
                scale: [1.0; 2],
                offset: [0.0; 2],
                aspect: 1.0,
                time: 0.0,
                mirror: 1.0,
                px: 0.001,
                resolution: [width as f32, height as f32],
                _pad: [0.0; 2],
            },
        );
        let view_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("view"),
            layout: &view_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: view_buf.as_entire_binding(),
            }],
        });
        let sampler = gpu::linear_sampler(device);

        // Hintergrund.
        let bg_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("background"),
            entries: &[
                gpu::uniform_entry(0, wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT),
                gpu::texture_entry(1),
                gpu::sampler_entry(2),
                gpu::uniform_entry(3, wgpu::ShaderStages::FRAGMENT),
            ],
        });
        let bg_module = gpu::shader(
            device,
            "background",
            include_str!("shaders/background.wgsl"),
            true,
        );
        let bg_pipeline = gpu::fullscreen_pipeline(
            device,
            "background",
            &bg_module,
            "fs_main",
            &bg_layout,
            HDR_FORMAT,
            None,
        );
        let bg_uniform = gpu::uniform_buffer(
            device,
            "background",
            &BackgroundUniform {
                color: [0.0; 4],
                tint: [0.0; 4],
                params: [1.0, 0.0, 0.0, 0.0],
            },
        );
        let placeholder = Self::camera_texture(device, 1, 1);
        let bg_group = Self::bg_group(
            device,
            &bg_layout,
            &view_buf,
            &placeholder,
            &sampler,
            &bg_uniform,
        );

        // Linien.
        let line_module = gpu::shader(device, "lines", include_str!("shaders/lines.wgsl"), true);
        let line_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("lines"),
            bind_group_layouts: &[Some(&view_layout)],
            immediate_size: 0,
        });
        let attrs = wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32x4, 3 => Float32x4];
        let line_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("lines"),
            layout: Some(&line_pl),
            vertex: wgpu::VertexState {
                module: &line_module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<LineInst>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &attrs,
                })],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &line_module,
                entry_point: Some("fs_main"),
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
        let line_capacity = 4096;
        let line_buf = Self::line_buffer(device, line_capacity);

        // Komposit.
        let composite_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("composite"),
            entries: &[
                gpu::texture_entry(0),
                gpu::texture_entry(1),
                gpu::sampler_entry(2),
                gpu::uniform_entry(3, wgpu::ShaderStages::FRAGMENT),
            ],
        });
        let composite_module = gpu::shader(
            device,
            "composite",
            include_str!("shaders/composite.wgsl"),
            false,
        );
        let composite_pipeline = gpu::fullscreen_pipeline(
            device,
            "composite",
            &composite_module,
            "fs_main",
            &composite_layout,
            output_format,
            None,
        );
        let composite_uniform = gpu::uniform_buffer(
            device,
            "composite",
            &CompositeUniform {
                bloom_intensity: 1.0,
                exposure: 1.0,
                srgb_output: 1.0,
                vignette: 0.0,
            },
        );

        Renderer {
            output_format,
            width,
            height,
            particles: Particles::new(device, &view_layout),
            bloom: Bloom::new(device, width, height),
            hdr: gpu::render_texture(device, "hdr", width, height, HDR_FORMAT),
            view_buf,
            view_layout,
            view_bg,
            sampler,
            bg_pipeline,
            bg_layout,
            bg_uniform,
            bg_group,
            camera: Some((placeholder, 1, 1)),
            camera_aspect: 4.0 / 3.0,
            line_pipeline,
            line_buf,
            line_capacity,
            lines: Vec::new(),
            composite_pipeline,
            composite_layout,
            composite_uniform,
            mirror: true,
            bloom_enabled: true,
            particle_amount: 1.0,
        }
    }

    fn camera_texture(device: &wgpu::Device, w: u32, h: u32) -> wgpu::Texture {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some("camera"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        })
    }

    fn bg_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        view_buf: &wgpu::Buffer,
        tex: &wgpu::Texture,
        sampler: &wgpu::Sampler,
        uniform: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        let view = tex.create_view(&Default::default());
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("background"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: view_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: uniform.as_entire_binding(),
                },
            ],
        })
    }

    fn line_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lines"),
            size: (capacity * std::mem::size_of::<LineInst>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        let (width, height) = (width.max(1), height.max(1));
        if (width, height) == (self.width, self.height) {
            return;
        }
        self.width = width;
        self.height = height;
        self.hdr = gpu::render_texture(device, "hdr", width, height, HDR_FORMAT);
        self.bloom.resize(device, width, height);
    }

    /// Lädt ein neues Kamerabild hoch.
    pub fn set_camera_frame(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &CameraFrame,
    ) {
        let (w, h) = (frame.width, frame.height);
        if w == 0 || h == 0 || frame.rgba.len() < (w * h * 4) as usize {
            return;
        }
        let needs_new = !matches!(&self.camera, Some((_, cw, ch)) if *cw == w && *ch == h);
        if needs_new {
            let tex = Self::camera_texture(device, w, h);
            self.bg_group = Self::bg_group(
                device,
                &self.bg_layout,
                &self.view_buf,
                &tex,
                &self.sampler,
                &self.bg_uniform,
            );
            self.camera = Some((tex, w, h));
        }
        if let Some((tex, _, _)) = &self.camera {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &frame.rgba[..(w * h * 4) as usize],
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(4 * w),
                    rows_per_image: Some(h),
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
        }
        self.camera_aspect = w as f32 / h as f32;
    }

    pub fn view_transform(&self, aspect: f32) -> ViewTransform {
        ViewTransform::new(aspect, self.width, self.height)
    }

    /// Funkenregen beim Zupfen.
    pub fn pluck_burst(
        &mut self,
        theme: &Theme,
        pos: Vec2,
        normal: Vec2,
        direction: f32,
        velocity: f32,
        pitch_t: f32,
    ) {
        let amount = theme.particles.amount * self.particle_amount;
        let n = ((12.0 + 110.0 * velocity) * amount) as usize;
        let base = theme.string_color(pitch_t);
        for _ in 0..n {
            let c = if fastrand::f32() < 0.5 {
                base
            } else {
                theme.particle_color(fastrand::f32())
            };
            let spread = (fastrand::f32() - 0.5) * 2.2;
            let dir = (normal * direction + normal.perp() * spread).normalize_or_zero();
            let speed = (0.08 + 0.9 * velocity) * (0.3 + fastrand::f32());
            let life = theme.particles.lifetime * (0.4 + 0.8 * fastrand::f32());
            self.particles.spawn(Particle {
                pos: pos.to_array(),
                vel: (dir * speed).to_array(),
                color: [c.0[0], c.0[1], c.0[2], 2.5 + 4.0 * velocity],
                life,
                max_life: life,
                size: theme.particles.size * (0.6 + 0.9 * fastrand::f32()),
                drag: 2.2,
            });
        }
    }

    /// Wenige Funken, z. B. entlang einer Saite, die gerade gespannt wird.
    pub fn sparkle(&mut self, theme: &Theme, pos: Vec2, color: Rgb, count: usize) {
        let amount = theme.particles.amount * self.particle_amount;
        let n = (count as f32 * amount).round() as usize;
        for _ in 0..n {
            let a = fastrand::f32() * std::f32::consts::TAU;
            let speed = 0.02 + 0.06 * fastrand::f32();
            let life = theme.particles.lifetime * (0.3 + 0.5 * fastrand::f32());
            self.particles.spawn(Particle {
                pos: pos.to_array(),
                vel: [a.cos() * speed, a.sin() * speed],
                color: [color.0[0], color.0[1], color.0[2], 2.0],
                life,
                max_life: life,
                size: theme.particles.size * 0.7,
                drag: 1.5,
            });
        }
    }

    fn build_lines(&mut self, scene: &Scene, theme: &Theme) {
        self.lines.clear();
        let t = scene.time;
        let st = &theme.strings;
        for s in &scene.strings {
            let base = theme.string_color(s.pitch_t);
            let mut intensity = st.intensity * (1.0 + s.energy.min(1.0) * 2.5 + s.highlight * 0.6);
            let mut color = base;
            let mut alpha = 1.0;
            if s.preview {
                alpha = 0.55 + 0.25 * (t * 8.0).sin();
            }
            if s.delete > 0.0 {
                color = base.lerp(Rgb([1.0, 0.05, 0.05]), s.delete);
                alpha *= 1.0 - 0.5 * s.delete * (0.5 + 0.5 * (t * 30.0).sin());
            }
            if s.energy > 0.0 {
                intensity *= 1.0 + 0.15 * (t * 40.0).sin() * s.energy.min(1.0);
            }
            let c = color.scale(intensity);
            let pts = string_points(s, t, 48);
            let width = st.width * (1.0 + s.energy.min(1.0) * 0.6 + s.highlight * 0.5);
            let glow = st.glow * (1.0 + s.energy.min(1.0) * 1.5);
            for w in pts.windows(2) {
                self.lines.push(LineInst {
                    p0: w[0].to_array(),
                    p1: w[1].to_array(),
                    color: [c.0[0], c.0[1], c.0[2], alpha],
                    width: [width, glow, 1.0, 0.0],
                });
            }
            // Aufhängepunkte.
            for p in [s.a, s.b] {
                let k = color.scale(st.intensity * 1.2);
                self.lines.push(LineInst {
                    p0: p.to_array(),
                    p1: p.to_array(),
                    color: [k.0[0], k.0[1], k.0[2], alpha],
                    width: [width * 2.2, glow * 0.8, 0.0, 0.0],
                });
            }
        }
        if scene.show_skeleton {
            let sk = &theme.skeleton;
            for h in &scene.hands {
                let base = match h.handedness {
                    Handedness::Left => sk.left,
                    Handedness::Right => sk.right,
                };
                let bone = base.scale(sk.intensity);
                for (a, b) in cam_core::BONES {
                    self.lines.push(LineInst {
                        p0: h.landmarks[a].truncate().to_array(),
                        p1: h.landmarks[b].truncate().to_array(),
                        color: [bone.0[0], bone.0[1], bone.0[2], h.alpha * 0.8],
                        width: [sk.bone_width, sk.glow, 0.0, 0.0],
                    });
                }
                for (i, p) in h.landmarks.iter().enumerate() {
                    let tip = lm::TIPS.contains(&i);
                    let pinch_tip = h.pinching && (i == lm::THUMB_TIP || i == lm::INDEX_TIP);
                    let (c, r) = if pinch_tip {
                        (sk.pinch.scale(sk.intensity * 2.5), sk.joint_radius * 1.6)
                    } else if tip {
                        (base.scale(sk.intensity * 1.6), sk.joint_radius * 1.2)
                    } else {
                        (base.scale(sk.intensity * 1.2), sk.joint_radius)
                    };
                    self.lines.push(LineInst {
                        p0: p.truncate().to_array(),
                        p1: p.truncate().to_array(),
                        color: [c.0[0], c.0[1], c.0[2], h.alpha],
                        width: [r, sk.glow * 1.2, 0.0, 0.0],
                    });
                }
            }
        }
    }

    /// Zeichnet die Szene nach `target` (Format wie bei `new` angegeben).
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        scene: &Scene,
        theme: &Theme,
        dt: f32,
    ) {
        let aspect = if scene.aspect > 0.0 {
            scene.aspect
        } else {
            self.camera_aspect
        };
        let vt = self.view_transform(aspect);
        queue.write_buffer(
            &self.view_buf,
            0,
            bytemuck::bytes_of(&ViewUniform {
                scale: vt.scale.to_array(),
                offset: [0.0; 2],
                aspect,
                time: scene.time,
                mirror: if self.mirror { 1.0 } else { 0.0 },
                px: vt.pixel_size(),
                resolution: [self.width as f32, self.height as f32],
                _pad: [0.0; 2],
            }),
        );
        let bgc = &theme.background;
        let has_camera = matches!(&self.camera, Some((_, w, _)) if *w > 1);
        queue.write_buffer(
            &self.bg_uniform,
            0,
            bytemuck::bytes_of(&BackgroundUniform {
                color: [bgc.color.0[0], bgc.color.0[1], bgc.color.0[2], 1.0],
                tint: [bgc.tint.0[0], bgc.tint.0[1], bgc.tint.0[2], bgc.tint_amount],
                params: [
                    bgc.brightness,
                    bgc.desaturate,
                    if has_camera { 1.0 } else { 0.0 },
                    bgc.vignette,
                ],
            }),
        );

        // Linien vorbereiten.
        self.build_lines(scene, theme);
        if self.lines.len() > self.line_capacity {
            self.line_capacity = self.lines.len().next_power_of_two();
            self.line_buf = Self::line_buffer(device, self.line_capacity);
        }
        if !self.lines.is_empty() {
            queue.write_buffer(&self.line_buf, 0, bytemuck::cast_slice(&self.lines));
        }

        // Partikel bewegen.
        self.particles.update(
            queue,
            encoder,
            dt.clamp(0.0, 0.1),
            theme.particles.gravity,
            scene.time,
        );

        // Szene ins HDR-Ziel.
        {
            let mut pass = gpu::pass(encoder, "scene", &self.hdr.1, Some(wgpu::Color::BLACK));
            pass.set_pipeline(&self.bg_pipeline);
            pass.set_bind_group(0, &self.bg_group, &[]);
            pass.draw(0..3, 0..1);
            if !self.lines.is_empty() {
                pass.set_pipeline(&self.line_pipeline);
                pass.set_bind_group(0, &self.view_bg, &[]);
                pass.set_vertex_buffer(0, self.line_buf.slice(..));
                pass.draw(0..6, 0..self.lines.len() as u32);
            }
            self.particles.draw(&mut pass, &self.view_bg);
        }

        // Bloom und Komposit.
        let b = &theme.bloom;
        let intensity = if self.bloom_enabled { b.intensity } else { 0.0 };
        let bloom_view = self.bloom.run(
            device,
            queue,
            encoder,
            &self.hdr.1,
            BloomParams {
                threshold: b.threshold,
                knee: b.knee.max(1e-3),
                intensity,
                radius: b.radius,
            },
        );
        queue.write_buffer(
            &self.composite_uniform,
            0,
            bytemuck::bytes_of(&CompositeUniform {
                bloom_intensity: intensity,
                exposure: 1.0,
                srgb_output: if self.output_format.is_srgb() {
                    1.0
                } else {
                    0.0
                },
                vignette: 0.25,
            }),
        );
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("composite"),
            layout: &self.composite_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&self.hdr.1),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(bloom_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: self.composite_uniform.as_entire_binding(),
                },
            ],
        });
        let mut pass = gpu::pass(encoder, "composite", target, Some(wgpu::Color::BLACK));
        pass.set_pipeline(&self.composite_pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
    }

    pub fn view_layout(&self) -> &wgpu::BindGroupLayout {
        &self.view_layout
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transform_roundtrip() {
        let vt = ViewTransform::new(4.0 / 3.0, 1920, 1080);
        let p = Vec2::new(0.5, 0.25);
        let px = vt.to_pixels(p);
        assert!((vt.from_pixels(px) - p).length() < 1e-4);
        // Kamerabild ist schmaler als das Fenster: Balken links und rechts.
        assert!(vt.to_pixels(Vec2::new(0.0, 0.5)).x > 100.0);
        assert!((vt.to_pixels(Vec2::new(0.0, 0.0)).y).abs() < 1e-3);
    }
}
