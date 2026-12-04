//! Small stereo reverb after Freeverb (comb filters plus allpasses).

const COMB: [usize; 6] = [1116, 1188, 1277, 1356, 1422, 1491];
const ALLPASS: [usize; 3] = [556, 441, 341];
const STEREO_SPREAD: usize = 23;

struct Comb {
    buf: Vec<f32>,
    idx: usize,
    store: f32,
}

impl Comb {
    fn new(len: usize) -> Self {
        Comb {
            buf: vec![0.0; len.max(1)],
            idx: 0,
            store: 0.0,
        }
    }

    #[inline]
    fn process(&mut self, x: f32, feedback: f32, damp: f32) -> f32 {
        let y = self.buf[self.idx];
        self.store = y * (1.0 - damp) + self.store * damp;
        self.buf[self.idx] = x + self.store * feedback;
        self.idx = (self.idx + 1) % self.buf.len();
        y
    }
}

struct Allpass {
    buf: Vec<f32>,
    idx: usize,
}

impl Allpass {
    fn new(len: usize) -> Self {
        Allpass {
            buf: vec![0.0; len.max(1)],
            idx: 0,
        }
    }

    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        let b = self.buf[self.idx];
        self.buf[self.idx] = x + b * 0.5;
        self.idx = (self.idx + 1) % self.buf.len();
        b - x
    }
}

pub struct Reverb {
    combs: [Vec<Comb>; 2],
    allpasses: [Vec<Allpass>; 2],
    pub room: f32,
    pub damp: f32,
}

impl Reverb {
    pub fn new(sample_rate: f32) -> Self {
        let scale = sample_rate / 44100.0;
        let mk = |spread: usize| -> (Vec<Comb>, Vec<Allpass>) {
            (
                COMB.iter()
                    .map(|l| Comb::new(((l + spread) as f32 * scale) as usize))
                    .collect(),
                ALLPASS
                    .iter()
                    .map(|l| Allpass::new(((l + spread) as f32 * scale) as usize))
                    .collect(),
            )
        };
        let (cl, al) = mk(0);
        let (cr, ar) = mk(STEREO_SPREAD);
        Reverb {
            combs: [cl, cr],
            allpasses: [al, ar],
            room: 0.82,
            damp: 0.35,
        }
    }

    /// Mono in, stereo out.
    #[inline]
    pub fn process(&mut self, x: f32) -> [f32; 2] {
        let input = x * 0.015;
        let mut out = [0.0; 2];
        for ((o, combs), allpasses) in out
            .iter_mut()
            .zip(self.combs.iter_mut())
            .zip(self.allpasses.iter_mut())
        {
            let mut acc = 0.0;
            for c in combs.iter_mut() {
                acc += c.process(input, self.room, self.damp);
            }
            for a in allpasses.iter_mut() {
                acc = a.process(acc);
            }
            *o = acc;
        }
        out
    }
}
