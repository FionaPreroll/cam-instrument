use anyhow::{Context, Result};
use tract_onnx::prelude::*;

/// Welche der mitgelieferten Netze geladen werden.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelKind {
    PalmDetection,
    LandmarkFull,
    LandmarkLite,
}

impl ModelKind {
    fn bytes(self) -> &'static [u8] {
        match self {
            ModelKind::PalmDetection => {
                include_bytes!("../../../models/palm_detection_full.onnx")
            }
            ModelKind::LandmarkFull => include_bytes!("../../../models/hand_landmark_full.onnx"),
            ModelKind::LandmarkLite => include_bytes!("../../../models/hand_landmark_lite.onnx"),
        }
    }

    fn input_size(self) -> usize {
        match self {
            ModelKind::PalmDetection => 192,
            ModelKind::LandmarkFull | ModelKind::LandmarkLite => 224,
        }
    }
}

/// Welche Inferenz-Bibliothek ein Modell ausführt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendKind {
    /// ONNX Runtime (schnell, braucht `libonnxruntime` zur Laufzeit).
    Ort,
    /// tract (reines Rust, immer verfügbar).
    Tract,
}

enum Inner {
    Tract(Arc<TypedRunnableModel>),
    #[cfg(feature = "ort")]
    Ort(parking_lot::Mutex<ort::session::Session>),
}

/// Ein geladenes Netz mit NHWC-Eingabe (1, N, N, 3), Werte 0..1.
pub struct Model {
    inner: Inner,
    size: usize,
}

impl Model {
    /// Lädt ein Modell mit dem gewünschten Backend. Ist ONNX Runtime nicht
    /// verfügbar, wird tract verwendet.
    pub fn load(kind: ModelKind, prefer: BackendKind) -> Result<Self> {
        #[cfg(feature = "ort")]
        if prefer == BackendKind::Ort {
            match ort_backend::load(kind) {
                Ok(m) => return Ok(m),
                Err(e) => tracing::debug!("ONNX Runtime nicht nutzbar, nehme tract: {e:#}"),
            }
        }
        let _ = prefer;
        Self::load_tract(kind)
    }

    fn load_tract(kind: ModelKind) -> Result<Self> {
        let size = kind.input_size();
        let mut bytes = kind.bytes();
        let plan = tract_onnx::onnx()
            .model_for_read(&mut bytes)
            .with_context(|| format!("Modell {kind:?} kann nicht gelesen werden"))?
            .with_input_fact(0, f32::fact([1, size, size, 3]).into())?
            .into_optimized()
            .with_context(|| format!("Modell {kind:?} kann nicht optimiert werden"))?
            .into_runnable()?;
        Ok(Model {
            inner: Inner::Tract(plan),
            size,
        })
    }

    pub fn backend(&self) -> BackendKind {
        match self.inner {
            Inner::Tract(_) => BackendKind::Tract,
            #[cfg(feature = "ort")]
            Inner::Ort(_) => BackendKind::Ort,
        }
    }

    pub fn input_size(&self) -> usize {
        self.size
    }

    /// Führt das Netz aus und gibt alle Ausgaben als flache `f32`-Vektoren zurück.
    pub fn run(&self, input: &[f32]) -> Result<Vec<Vec<f32>>> {
        match &self.inner {
            Inner::Tract(plan) => {
                let t = Tensor::from_shape(&[1, self.size, self.size, 3], input)?;
                let out = plan.run(tvec!(t.into_tvalue()))?;
                out.iter()
                    .map(|v| Ok(v.to_plain_array_view::<f32>()?.iter().copied().collect()))
                    .collect()
            }
            #[cfg(feature = "ort")]
            Inner::Ort(session) => ort_backend::run(session, self.size, input),
        }
    }
}

#[cfg(feature = "ort")]
mod ort_backend {
    use std::path::PathBuf;
    use std::sync::OnceLock;

    use anyhow::{Result, anyhow};
    use ort::session::Session;
    use ort::value::TensorRef;

    use super::{Inner, Model, ModelKind};

    /// Kandidaten für `libonnxruntime`, in dieser Reihenfolge.
    fn candidates() -> Vec<PathBuf> {
        let mut c = Vec::new();
        if let Ok(p) = std::env::var("ORT_DYLIB_PATH")
            && !p.is_empty()
        {
            c.push(PathBuf::from(p));
        }
        #[cfg(target_os = "macos")]
        let names = ["libonnxruntime.dylib"];
        #[cfg(not(target_os = "macos"))]
        let names = ["libonnxruntime.so", "libonnxruntime.so.1"];
        if let Ok(exe) = std::env::current_exe()
            && let Some(dir) = exe.parent()
        {
            for n in names {
                c.push(dir.join(n));
                c.push(dir.join("../Frameworks").join(n));
                c.push(dir.join("../lib").join(n));
            }
        }
        for dir in [
            "/opt/homebrew/lib",
            "/usr/local/lib",
            "/usr/lib",
            "/usr/lib64",
            "/usr/lib/x86_64-linux-gnu",
            "/usr/lib/aarch64-linux-gnu",
        ] {
            for n in names {
                c.push(PathBuf::from(dir).join(n));
            }
        }
        c
    }

    /// Initialisiert ONNX Runtime einmal pro Prozess.
    fn init() -> Result<&'static PathBuf, String> {
        static INIT: OnceLock<Result<PathBuf, String>> = OnceLock::new();
        INIT.get_or_init(|| {
            let path = candidates()
                .into_iter()
                .find(|p| p.exists())
                .ok_or_else(|| "keine libonnxruntime gefunden".to_string())?;
            let builder = std::panic::catch_unwind(|| ort::init_from(&path))
                .map_err(|_| "ONNX Runtime ist inkompatibel".to_string())?
                .map_err(|e| format!("{}: {e}", path.display()))?;
            builder.with_name("cam-instrument").commit();
            tracing::info!("ONNX Runtime geladen: {}", path.display());
            Ok(path)
        })
        .as_ref()
        .map_err(|e| e.clone())
    }

    pub(super) fn load(kind: ModelKind) -> Result<Model> {
        init().map_err(|e| anyhow!(e))?;
        let size = kind.input_size();
        let build = || -> Result<Session> {
            let mut builder = Session::builder()?;
            #[cfg(target_os = "macos")]
            {
                builder = builder
                    .with_execution_providers([ort::ep::CoreML::default().build()])
                    .map_err(|e| anyhow!("{e}"))?;
            }
            builder = builder
                .with_intra_threads(threads())
                .map_err(|e| anyhow!("{e}"))?;
            Ok(builder.commit_from_memory(kind.bytes())?)
        };
        let session = std::panic::catch_unwind(build)
            .map_err(|_| anyhow!("ONNX Runtime ist abgestürzt"))??;
        Ok(Model {
            inner: Inner::Ort(parking_lot::Mutex::new(session)),
            size,
        })
    }

    fn threads() -> usize {
        std::thread::available_parallelism()
            .map(|n| n.get().clamp(1, 4))
            .unwrap_or(2)
    }

    pub(super) fn run(
        session: &parking_lot::Mutex<Session>,
        size: usize,
        input: &[f32],
    ) -> Result<Vec<Vec<f32>>> {
        let mut session = session.lock();
        let t = TensorRef::from_array_view(([1usize, size, size, 3], input))?;
        let outputs = session.run(ort::inputs![t])?;
        let mut out = Vec::with_capacity(outputs.len());
        for (_, v) in outputs.iter() {
            let (_, data) = v.try_extract_tensor::<f32>()?;
            out.push(data.to_vec());
        }
        Ok(out)
    }
}
