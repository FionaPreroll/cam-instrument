//! Rendert eine Beispielszene ohne Fenster in eine PNG-Datei:
//! `cargo run --release -p cam-render --example snapshot -- bild.png [Farbschema]`
//!
//! Nützlich, um Farbschemata und Effekte ohne Kamera zu prüfen.

use cam_core::synth::SynthHand;
use cam_core::{CameraFrame, Handedness};
use cam_render::{HandVisual, Renderer, Scene, StringVisual, Theme};
use glam::Vec2;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let out = args
        .get(1)
        .cloned()
        .unwrap_or_else(|| "snapshot.png".into());
    let theme_name = args.get(2).cloned().unwrap_or_else(|| "Neon".into());
    let theme = Theme::builtin()
        .into_iter()
        .find(|t| t.name.eq_ignore_ascii_case(&theme_name))
        .ok_or_else(|| anyhow::anyhow!("Farbschema {theme_name} unbekannt"))?;

    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter =
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))?;
    println!("GPU: {}", adapter.get_info().name);
    let (device, queue) =
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))?;

    let (w, h) = (1280u32, 720u32);
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("target"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = target.create_view(&Default::default());
    let mut renderer = Renderer::new(&device, format, w, h);

    // Kamerabild: ein Verlauf mit etwas Struktur als Ersatz.
    let (cw, ch) = (640u32, 480u32);
    let mut rgba = Vec::with_capacity((cw * ch * 4) as usize);
    for y in 0..ch {
        for x in 0..cw {
            let v = ((x as f32 / cw as f32) * 120.0 + (y as f32 / ch as f32) * 80.0) as u8;
            let stripe = if (x / 40 + y / 40) % 2 == 0 { 20 } else { 0 };
            rgba.extend_from_slice(&[v + stripe, v / 2 + 40, 160 - v / 2, 255]);
        }
    }
    let frame = CameraFrame {
        width: cw,
        height: ch,
        rgba,
        ts: 0.0,
        seq: 0,
    };
    renderer.set_camera_frame(&device, &queue, &frame);
    let aspect = frame.aspect();

    let strings: Vec<StringVisual> = (0..5)
        .map(|i| {
            let y = 0.28 + i as f32 * 0.11;
            StringVisual {
                id: i,
                a: Vec2::new(0.25 + i as f32 * 0.03, y),
                b: Vec2::new(1.1 - i as f32 * 0.05, y + 0.04),
                pitch_t: i as f32 / 4.0,
                energy: if i == 2 {
                    0.5
                } else if i == 3 {
                    0.15
                } else {
                    0.0
                },
                last_pluck: 0.0,
                pluck_t: 0.3,
                push: if i == 4 { Some((0.55, 0.03)) } else { None },
                highlight: 0.0,
                delete: 0.0,
                preview: false,
            }
        })
        .collect();
    let left = SynthHand::new(1, Handedness::Left, Vec2::new(0.35, 0.95), 0.14)
        .with_pinch(1.0)
        .build();
    let right = SynthHand::new(2, Handedness::Right, Vec2::new(0.95, 0.98), 0.15)
        .with_curl([1.0, 0.0, 1.0, 1.0, 1.0])
        .build();
    let hands = [(&left, true), (&right, false)]
        .iter()
        .map(|(h, pinching)| HandVisual {
            landmarks: h.landmarks,
            handedness: h.handedness,
            pinching: *pinching,
            alpha: 1.0,
        })
        .collect();
    let mut scene = Scene {
        aspect,
        strings,
        hands,
        show_skeleton: true,
        time: 0.0,
    };

    // Einige Bilder simulieren, damit Partikel unterwegs sind.
    let s = scene.strings[2];
    renderer.pluck_burst(
        &theme,
        s.a.lerp(s.b, 0.3),
        (s.b - s.a).perp().normalize(),
        1.0,
        1.0,
        s.pitch_t,
    );
    for i in 0..12 {
        scene.time = 0.1 + i as f32 / 60.0;
        let mut enc = device.create_command_encoder(&Default::default());
        renderer.render(&device, &queue, &mut enc, &view, &scene, &theme, 1.0 / 60.0);
        queue.submit([enc.finish()]);
    }

    // Zurücklesen.
    let bpr = (w * 4).div_ceil(256) * 256;
    let buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("readback"),
        size: (bpr * h) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = device.create_command_encoder(&Default::default());
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &target,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bpr),
                rows_per_image: Some(h),
            },
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    queue.submit([enc.finish()]);
    buf.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    device.poll(wgpu::PollType::wait_indefinitely())?;
    let data = buf
        .slice(..)
        .get_mapped_range()
        .map_err(|e| anyhow::anyhow!("{e:?}"))?;
    let mut img = image::RgbaImage::new(w, h);
    for y in 0..h {
        let row = &data[(y * bpr) as usize..(y * bpr + w * 4) as usize];
        for x in 0..w {
            let i = (x * 4) as usize;
            img.put_pixel(x, y, image::Rgba([row[i], row[i + 1], row[i + 2], 255]));
        }
    }
    img.save(&out)?;
    println!("{out} gespeichert");
    Ok(())
}
