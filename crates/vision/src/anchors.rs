//! SSD-Anker der MediaPipe Palm Detection (192×192).

#[derive(Debug, Clone, Copy)]
pub struct Anchor {
    pub cx: f32,
    pub cy: f32,
}

/// Erzeugt die 2016 Anker wie `SsdAnchorsCalculator` mit
/// num_layers=4, strides=[8,16,16,16], aspect_ratios=[1.0],
/// interpolated_scale_aspect_ratio=1.0, fixed_anchor_size=true.
pub fn palm_anchors(input_size: usize) -> Vec<Anchor> {
    let strides = [8usize, 16, 16, 16];
    let mut anchors = Vec::new();
    let mut layer = 0;
    while layer < strides.len() {
        // Aufeinanderfolgende Layer mit gleichem Stride teilen sich die Feature-Map.
        let mut per_cell = 0;
        let mut last = layer;
        while last < strides.len() && strides[last] == strides[layer] {
            // Ein Seitenverhältnis (1.0) plus ein interpolierter Anker.
            per_cell += 2;
            last += 1;
        }
        let fm = input_size.div_ceil(strides[layer]);
        for y in 0..fm {
            for x in 0..fm {
                let cx = (x as f32 + 0.5) / fm as f32;
                let cy = (y as f32 + 0.5) / fm as f32;
                for _ in 0..per_cell {
                    anchors.push(Anchor { cx, cy });
                }
            }
        }
        layer = last;
    }
    anchors
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn count_matches_model_output() {
        let a = palm_anchors(192);
        assert_eq!(a.len(), 2016);
        assert!((a[0].cx - 0.5 / 24.0).abs() < 1e-6);
        assert!((a[2015].cy - 11.5 / 12.0).abs() < 1e-6);
    }
}
