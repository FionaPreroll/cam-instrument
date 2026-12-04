use cam_core::CameraFrame;
use glam::Vec2;

/// Rotated rectangle in pixel coordinates of the camera image.
///
/// `rotation` follows the MediaPipe convention (radians, image y points
/// down). A point `(u, v)` in the unit square of the crop maps into the
/// image like this:
/// `l = ((u - 0.5) * w, (v - 0.5) * h)`, rotated by `rotation`, plus `center`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RotRect {
    pub center: Vec2,
    pub w: f32,
    pub h: f32,
    pub rotation: f32,
}

impl RotRect {
    /// Maps a point from the crop (0..1) into the image (pixels).
    #[inline]
    pub fn to_image(&self, uv: Vec2) -> Vec2 {
        let l = Vec2::new((uv.x - 0.5) * self.w, (uv.y - 0.5) * self.h);
        let (s, c) = self.rotation.sin_cos();
        self.center + Vec2::new(c * l.x - s * l.y, s * l.x + c * l.y)
    }

    /// Inverse of [`Self::to_image`].
    #[inline]
    pub fn to_local(&self, p: Vec2) -> Vec2 {
        let d = p - self.center;
        let (s, c) = self.rotation.sin_cos();
        let l = Vec2::new(c * d.x + s * d.y, -s * d.x + c * d.y);
        Vec2::new(l.x / self.w + 0.5, l.y / self.h + 0.5)
    }

    /// Axis-aligned bounds as (min, max).
    pub fn aabb(&self) -> (Vec2, Vec2) {
        let corners = [
            self.to_image(Vec2::new(0.0, 0.0)),
            self.to_image(Vec2::new(1.0, 0.0)),
            self.to_image(Vec2::new(0.0, 1.0)),
            self.to_image(Vec2::new(1.0, 1.0)),
        ];
        let mut mn = corners[0];
        let mut mx = corners[0];
        for c in &corners[1..] {
            mn = mn.min(*c);
            mx = mx.max(*c);
        }
        (mn, mx)
    }

    /// Overlap of two rectangles (via their axis-aligned bounds).
    pub fn iou(&self, other: &RotRect) -> f32 {
        let (a0, a1) = self.aabb();
        let (b0, b1) = other.aabb();
        iou(a0, a1, b0, b1)
    }

    /// Shifts, squares (longer side) and scales the rectangle like
    /// MediaPipe's `RectTransformationCalculator`.
    pub fn transformed(&self, scale: f32, shift: Vec2) -> RotRect {
        let (s, c) = self.rotation.sin_cos();
        let sx = self.w * shift.x;
        let sy = self.h * shift.y;
        let center = self.center + Vec2::new(sx * c - sy * s, sx * s + sy * c);
        let long = self.w.max(self.h) * scale;
        RotRect {
            center,
            w: long,
            h: long,
            rotation: self.rotation,
        }
    }
}

pub fn iou(a0: Vec2, a1: Vec2, b0: Vec2, b1: Vec2) -> f32 {
    let i0 = a0.max(b0);
    let i1 = a1.min(b1);
    let inter = (i1 - i0).max(Vec2::ZERO);
    let inter = inter.x * inter.y;
    let area = |p: Vec2, q: Vec2| ((q - p).x * (q - p).y).max(0.0);
    let union = area(a0, a1) + area(b0, b1) - inter;
    if union <= 0.0 { 0.0 } else { inter / union }
}

/// Normalises an angle to (-π, π].
pub fn normalize_angle(a: f32) -> f32 {
    use std::f32::consts::PI;
    let mut a = a % (2.0 * PI);
    if a > PI {
        a -= 2.0 * PI;
    } else if a <= -PI {
        a += 2.0 * PI;
    }
    a
}

/// How pixels outside the camera image are filled when cropping.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Border {
    /// Black, as MediaPipe does for palm detection (letterbox).
    Zero,
    /// Repeat the nearest edge pixel, as MediaPipe does for the landmark
    /// crop. With black borders the landmark model loses hands that are
    /// partly outside the image much earlier.
    Replicate,
}

/// Brightness mapping applied while cropping (lookup table per 8-bit
/// value, result 0..1). Used to brighten dark camera images.
#[derive(Debug, Clone)]
pub struct Levels {
    lut: [f32; 256],
    /// Black point that is mapped to 0.
    pub black: f32,
    /// Gain applied after the black point (1 = unchanged).
    pub gain: f32,
}

impl Default for Levels {
    fn default() -> Self {
        Levels::new(0.0, 1.0)
    }
}

impl Levels {
    pub fn new(black: f32, gain: f32) -> Levels {
        let mut lut = [0.0; 256];
        for (i, v) in lut.iter_mut().enumerate() {
            *v = ((i as f32 - black) * gain / 255.0).clamp(0.0, 1.0);
        }
        Levels { lut, black, gain }
    }

    pub fn is_identity(&self) -> bool {
        self.black == 0.0 && self.gain == 1.0
    }
}

/// Brightness statistics of a frame (8-bit luma, sampled sparsely).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LightStats {
    pub mean: f32,
    /// 2nd percentile.
    pub low: f32,
    /// 98th percentile.
    pub high: f32,
}

impl LightStats {
    pub fn measure(frame: &CameraFrame) -> LightStats {
        let (w, h) = (frame.width as usize, frame.height as usize);
        if w == 0 || h == 0 {
            return LightStats::default();
        }
        let mut hist = [0u32; 256];
        let step = 8;
        let mut n = 0u32;
        let mut sum = 0u64;
        for y in (0..h).step_by(step) {
            for x in (0..w).step_by(step) {
                let i = (y * w + x) * 4;
                let px = &frame.rgba[i..i + 3];
                let l = (px[0] as u32 * 77 + px[1] as u32 * 150 + px[2] as u32 * 29) >> 8;
                hist[l as usize] += 1;
                sum += l as u64;
                n += 1;
            }
        }
        let pct = |q: f32| {
            let target = (n as f32 * q) as u32;
            let mut acc = 0;
            for (i, c) in hist.iter().enumerate() {
                acc += c;
                if acc > target {
                    return i as f32;
                }
            }
            255.0
        };
        LightStats {
            mean: sum as f32 / n.max(1) as f32,
            low: pct(0.02),
            high: pct(0.98),
        }
    }

    /// Black point and gain that stretch a dark image towards the full
    /// range. Bright images are left alone (gain 1).
    pub fn boost(&self, max_gain: f32) -> (f32, f32) {
        if self.high >= 215.0 {
            return (0.0, 1.0);
        }
        let black = self.low * 0.5;
        let gain = (235.0 / (self.high - black).max(1.0)).clamp(1.0, max_gain.max(1.0));
        if gain < 1.1 {
            (0.0, 1.0)
        } else {
            (black, gain)
        }
    }
}

/// Crops `rect` from the image and writes it, bilinearly interpolated,
/// as an NHWC float tensor (values 0..1) of size `size`×`size` into `out`.
pub fn warp_to_tensor(
    frame: &CameraFrame,
    rect: &RotRect,
    size: usize,
    border: Border,
    levels: &Levels,
    out: &mut Vec<f32>,
) {
    out.clear();
    out.resize(size * size * 3, 0.0);
    let w = frame.width as i32;
    let h = frame.height as i32;
    if w == 0 || h == 0 {
        return;
    }
    let src = &frame.rgba;
    let lut = &levels.lut;
    let inv = 1.0 / size as f32;
    let (s, c) = rect.rotation.sin_cos();
    let px = |x: i32, y: i32| -> [f32; 3] {
        let (x, y) = match border {
            Border::Zero => {
                if x < 0 || y < 0 || x >= w || y >= h {
                    return [0.0; 3];
                }
                (x, y)
            }
            Border::Replicate => (x.clamp(0, w - 1), y.clamp(0, h - 1)),
        };
        let i = ((y * w + x) * 4) as usize;
        [
            lut[src[i] as usize],
            lut[src[i + 1] as usize],
            lut[src[i + 2] as usize],
        ]
    };
    for v in 0..size {
        let ly = ((v as f32 + 0.5) * inv - 0.5) * rect.h;
        for u in 0..size {
            let lx = ((u as f32 + 0.5) * inv - 0.5) * rect.w;
            let x = rect.center.x + c * lx - s * ly - 0.5;
            let y = rect.center.y + s * lx + c * ly - 0.5;
            let x0 = x.floor();
            let y0 = y.floor();
            let fx = x - x0;
            let fy = y - y0;
            let (x0, y0) = (x0 as i32, y0 as i32);
            let p00 = px(x0, y0);
            let p10 = px(x0 + 1, y0);
            let p01 = px(x0, y0 + 1);
            let p11 = px(x0 + 1, y0 + 1);
            let o = (v * size + u) * 3;
            for ch in 0..3 {
                let top = p00[ch] + (p10[ch] - p00[ch]) * fx;
                let bot = p01[ch] + (p11[ch] - p01[ch]) * fx;
                out[o + ch] = top + (bot - top) * fy;
            }
        }
    }
}

/// How far (as a fraction of its size) a rectangle sticks out of the image.
pub fn outside_fraction(rect: &RotRect, width: f32, height: f32) -> f32 {
    let (mn, mx) = rect.aabb();
    let size = (mx - mn).max(Vec2::splat(1.0));
    let over = Vec2::new(
        (-mn.x).max(0.0) + (mx.x - width).max(0.0),
        (-mn.y).max(0.0) + (mx.y - height).max(0.0),
    );
    (over / size).max_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn to_image_and_back() {
        let r = RotRect {
            center: Vec2::new(100.0, 80.0),
            w: 50.0,
            h: 40.0,
            rotation: 0.7,
        };
        let uv = Vec2::new(0.2, 0.9);
        let p = r.to_image(uv);
        assert!((r.to_local(p) - uv).length() < 1e-4);
        assert!((r.to_image(Vec2::splat(0.5)) - r.center).length() < 1e-4);
    }

    #[test]
    fn shift_moves_up_for_upright_rect() {
        let r = RotRect {
            center: Vec2::new(100.0, 100.0),
            w: 20.0,
            h: 20.0,
            rotation: 0.0,
        };
        let t = r.transformed(2.0, Vec2::new(0.0, -0.5));
        assert!((t.center - Vec2::new(100.0, 90.0)).length() < 1e-4);
        assert_eq!(t.w, 40.0);
    }

    #[test]
    fn warp_identity_copies_pixels() {
        let mut f = CameraFrame::solid(4, 4, [0, 0, 0, 255]);
        // Pixel (1, 2) white.
        let i = (2 * 4 + 1) * 4;
        f.rgba[i..i + 3].copy_from_slice(&[255, 255, 255]);
        let r = RotRect {
            center: Vec2::new(2.0, 2.0),
            w: 4.0,
            h: 4.0,
            rotation: 0.0,
        };
        let mut out = Vec::new();
        warp_to_tensor(&f, &r, 4, Border::Zero, &Levels::default(), &mut out);
        assert!((out[(2 * 4 + 1) * 3] - 1.0).abs() < 1e-5);
        assert!(out[(4 + 1) * 3].abs() < 1e-5);
    }

    #[test]
    fn replicate_border_repeats_edge_pixels() {
        let f = CameraFrame::solid(4, 4, [255, 255, 255, 255]);
        // Twice as large as the image: half of the crop lies outside.
        let r = RotRect {
            center: Vec2::new(2.0, 2.0),
            w: 8.0,
            h: 8.0,
            rotation: 0.0,
        };
        let mut out = Vec::new();
        warp_to_tensor(&f, &r, 4, Border::Zero, &Levels::default(), &mut out);
        assert!(out[0].abs() < 1e-5, "corner outside the image is black");
        warp_to_tensor(&f, &r, 4, Border::Replicate, &Levels::default(), &mut out);
        assert!((out[0] - 1.0).abs() < 1e-5, "corner repeats the edge");
        assert!(outside_fraction(&r, 4.0, 4.0) > 0.4);
    }

    #[test]
    fn dark_images_are_brightened() {
        let dark = CameraFrame::solid(64, 64, [40, 40, 40, 255]);
        let stats = LightStats::measure(&dark);
        assert!((stats.mean - 40.0).abs() < 1.5);
        let (black, gain) = stats.boost(3.0);
        assert!(gain > 1.5, "gain {gain}");
        let levels = Levels::new(black, gain);
        assert!(levels.lut[40] > 40.0 / 255.0 * 1.4);
        let bright = CameraFrame::solid(64, 64, [230, 230, 230, 255]);
        assert_eq!(LightStats::measure(&bright).boost(3.0), (0.0, 1.0));
    }
}
