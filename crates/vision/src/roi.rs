use cam_core::CameraFrame;
use glam::Vec2;

/// Gedrehtes Rechteck in Pixelkoordinaten des Kamerabilds.
///
/// `rotation` folgt der MediaPipe-Konvention (Bogenmaß, Bild-y zeigt nach
/// unten). Ein Punkt `(u, v)` im Einheitsquadrat des Ausschnitts wird so ins
/// Bild abgebildet:
/// `l = ((u - 0.5) * w, (v - 0.5) * h)`, gedreht um `rotation`, plus `center`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RotRect {
    pub center: Vec2,
    pub w: f32,
    pub h: f32,
    pub rotation: f32,
}

impl RotRect {
    /// Bildet einen Punkt aus dem Ausschnitt (0..1) ins Bild (Pixel) ab.
    #[inline]
    pub fn to_image(&self, uv: Vec2) -> Vec2 {
        let l = Vec2::new((uv.x - 0.5) * self.w, (uv.y - 0.5) * self.h);
        let (s, c) = self.rotation.sin_cos();
        self.center + Vec2::new(c * l.x - s * l.y, s * l.x + c * l.y)
    }

    /// Umkehrung von [`Self::to_image`].
    #[inline]
    pub fn to_local(&self, p: Vec2) -> Vec2 {
        let d = p - self.center;
        let (s, c) = self.rotation.sin_cos();
        let l = Vec2::new(c * d.x + s * d.y, -s * d.x + c * d.y);
        Vec2::new(l.x / self.w + 0.5, l.y / self.h + 0.5)
    }

    /// Achsenparallele Hülle als (min, max).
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

    /// Überlappung zweier Rechtecke (über ihre achsenparallelen Hüllen).
    pub fn iou(&self, other: &RotRect) -> f32 {
        let (a0, a1) = self.aabb();
        let (b0, b1) = other.aabb();
        iou(a0, a1, b0, b1)
    }

    /// Verschiebt, quadriert (längere Seite) und skaliert das Rechteck wie
    /// MediaPipes `RectTransformationCalculator`.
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

/// Normalisiert einen Winkel auf (-π, π].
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

/// Schneidet `rect` aus dem Bild aus und schreibt ihn bilinear interpoliert
/// als NHWC-Float-Tensor (Werte 0..1) der Größe `size`×`size` nach `out`.
/// Bereiche außerhalb des Bilds werden schwarz.
pub fn warp_to_tensor(frame: &CameraFrame, rect: &RotRect, size: usize, out: &mut Vec<f32>) {
    out.clear();
    out.resize(size * size * 3, 0.0);
    let w = frame.width as i32;
    let h = frame.height as i32;
    let src = &frame.rgba;
    let inv = 1.0 / size as f32;
    let (s, c) = rect.rotation.sin_cos();
    let px = |x: i32, y: i32| -> [f32; 3] {
        if x < 0 || y < 0 || x >= w || y >= h {
            return [0.0; 3];
        }
        let i = ((y * w + x) * 4) as usize;
        [src[i] as f32, src[i + 1] as f32, src[i + 2] as f32]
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
                out[o + ch] = (top + (bot - top) * fy) * (1.0 / 255.0);
            }
        }
    }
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
        // Pixel (1, 2) weiß.
        let i = (2 * 4 + 1) * 4;
        f.rgba[i..i + 3].copy_from_slice(&[255, 255, 255]);
        let r = RotRect {
            center: Vec2::new(2.0, 2.0),
            w: 4.0,
            h: 4.0,
            rotation: 0.0,
        };
        let mut out = Vec::new();
        warp_to_tensor(&f, &r, 4, &mut out);
        assert!((out[(2 * 4 + 1) * 3] - 1.0).abs() < 1e-5);
        assert!(out[(1 * 4 + 1) * 3].abs() < 1e-5);
    }
}
