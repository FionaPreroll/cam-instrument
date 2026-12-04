/// Ein Kamerabild als RGBA8, zeilenweise, ohne Padding.
#[derive(Debug, Clone)]
pub struct CameraFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// Aufnahmezeitpunkt in Sekunden (siehe [`crate::time`]).
    pub ts: f64,
    /// Fortlaufende Nummer des Bilds.
    pub seq: u64,
}

impl CameraFrame {
    pub fn aspect(&self) -> f32 {
        self.width as f32 / self.height.max(1) as f32
    }

    /// Einfarbiges Bild, z. B. als Platzhalter ohne Kamera.
    pub fn solid(width: u32, height: u32, rgba: [u8; 4]) -> Self {
        let mut data = Vec::with_capacity((width * height * 4) as usize);
        for _ in 0..width * height {
            data.extend_from_slice(&rgba);
        }
        CameraFrame {
            width,
            height,
            rgba: data,
            ts: 0.0,
            seq: 0,
        }
    }

    /// Aus einem RGB8-Puffer.
    pub fn from_rgb(width: u32, height: u32, rgb: &[u8], ts: f64, seq: u64) -> Self {
        let mut rgba = Vec::with_capacity((width * height * 4) as usize);
        for px in rgb.as_chunks::<3>().0 {
            rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
        }
        CameraFrame {
            width,
            height,
            rgba,
            ts,
            seq,
        }
    }
}
