//! Themes as TOML.

use std::path::Path;

use anyhow::{Context, Result, anyhow};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Linear RGB color (read from hex values in sRGB space).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgb(pub [f32; 3]);

impl Rgb {
    pub fn parse(s: &str) -> Result<Rgb> {
        let h = s.trim().trim_start_matches('#');
        if h.len() != 6 {
            return Err(anyhow!("color \"{s}\" is not #RRGGBB"));
        }
        let v = u32::from_str_radix(h, 16).map_err(|_| anyhow!("color \"{s}\" is invalid"))?;
        let c = |shift: u32| srgb_to_linear(((v >> shift) & 0xFF) as f32 / 255.0);
        Ok(Rgb([c(16), c(8), c(0)]))
    }

    pub fn to_hex(self) -> String {
        let c = |x: f32| (linear_to_srgb(x.clamp(0.0, 1.0)) * 255.0).round() as u32;
        format!(
            "#{:02x}{:02x}{:02x}",
            c(self.0[0]),
            c(self.0[1]),
            c(self.0[2])
        )
    }

    pub fn lerp(self, o: Rgb, t: f32) -> Rgb {
        Rgb(std::array::from_fn(|i| {
            self.0[i] + (o.0[i] - self.0[i]) * t
        }))
    }

    pub fn scale(self, k: f32) -> Rgb {
        Rgb(self.0.map(|x| x * k))
    }

    /// As sRGB bytes for the UI (egui).
    pub fn to_srgb8(self) -> [u8; 3] {
        self.0
            .map(|x| (linear_to_srgb(x.clamp(0.0, 1.0)) * 255.0).round() as u8)
    }
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(c: f32) -> f32 {
    if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

impl Serialize for Rgb {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_hex())
    }
}

impl<'de> Deserialize<'de> for Rgb {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Rgb::parse(&s).map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Background {
    pub color: Rgb,
    pub tint: Rgb,
    pub tint_amount: f32,
    pub brightness: f32,
    pub desaturate: f32,
    pub vignette: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Strings {
    /// Gradient from low to high strings.
    pub colors: Vec<Rgb>,
    pub width: f32,
    pub glow: f32,
    pub intensity: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Skeleton {
    pub left: Rgb,
    pub right: Rgb,
    pub pinch: Rgb,
    pub joint_radius: f32,
    pub bone_width: f32,
    pub glow: f32,
    pub intensity: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Particles {
    pub colors: Vec<Rgb>,
    pub lifetime: f32,
    pub gravity: f32,
    /// Factor on the number of particles.
    pub amount: f32,
    pub size: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bloom {
    pub threshold: f32,
    pub knee: f32,
    pub intensity: f32,
    pub radius: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Theme {
    pub name: String,
    pub background: Background,
    pub strings: Strings,
    pub skeleton: Skeleton,
    pub particles: Particles,
    pub bloom: Bloom,
}

const BUILTIN: [&str; 5] = [
    include_str!("../../../themes/neon.toml"),
    include_str!("../../../themes/aurora.toml"),
    include_str!("../../../themes/campfire.toml"),
    include_str!("../../../themes/ice.toml"),
    include_str!("../../../themes/mono.toml"),
];

impl Theme {
    pub fn from_toml(text: &str) -> Result<Theme> {
        let t: Theme = toml::from_str(text)?;
        if t.strings.colors.is_empty() || t.particles.colors.is_empty() {
            return Err(anyhow!("theme \"{}\" needs at least one color", t.name));
        }
        Ok(t)
    }

    pub fn load(path: &Path) -> Result<Theme> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("cannot read {}", path.display()))?;
        Theme::from_toml(&text).with_context(|| format!("theme {}", path.display()))
    }

    /// The built-in themes.
    pub fn builtin() -> Vec<Theme> {
        BUILTIN
            .iter()
            .map(|t| Theme::from_toml(t).expect("built-in theme is valid"))
            .collect()
    }

    /// Color of a string, `t` from 0 (low) to 1 (high).
    pub fn string_color(&self, t: f32) -> Rgb {
        gradient(&self.strings.colors, t)
    }

    pub fn particle_color(&self, t: f32) -> Rgb {
        gradient(&self.particles.colors, t)
    }
}

fn gradient(colors: &[Rgb], t: f32) -> Rgb {
    match colors.len() {
        0 => Rgb([1.0; 3]),
        1 => colors[0],
        n => {
            let x = t.clamp(0.0, 1.0) * (n - 1) as f32;
            let i = (x.floor() as usize).min(n - 2);
            colors[i].lerp(colors[i + 1], x - i as f32)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_themes_parse() {
        let t = Theme::builtin();
        assert_eq!(t.len(), 5);
        assert_eq!(t[0].name, "Neon");
    }

    #[test]
    fn hex_roundtrip() {
        let c = Rgb::parse("#ff8000").unwrap();
        assert_eq!(c.to_hex(), "#ff8000");
        assert!(Rgb::parse("ff80").is_err());
    }

    #[test]
    fn theme_roundtrip() {
        let t = Theme::builtin().remove(2);
        let text = toml::to_string(&t).unwrap();
        let back = Theme::from_toml(&text).unwrap();
        assert_eq!(back.name, t.name);
        assert_eq!(back.strings.colors.len(), t.strings.colors.len());
    }
}
