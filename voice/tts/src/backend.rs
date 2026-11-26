//! Runtime device selection with a type-erased interface over XN's typed devices.
//!
//! Duration calculations cover short, bounded text chunks; integer-to-float conversions are
//! therefore exact well beyond their possible range in this application.
#![allow(clippy::cast_precision_loss)]

use crate::assets::{Assets, Voice};
use crate::farsi;
use crate::model::{Generation, TtsModel, VoiceState};
use crate::tokenizer::Tokenizer;
use anyhow::{Result, bail};
use clap::ValueEnum;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use xn::BackendQ;

/// Accelerators are compiled only when their corresponding Cargo feature is enabled.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ValueEnum)]
pub enum DeviceChoice {
    /// Try CUDA, then Metal, then Vulkan; initialization failure falls back to CPU.
    #[default]
    Auto,
    Cpu,
    Cuda,
    Metal,
    Vulkan,
}

impl DeviceChoice {
    #[must_use]
    pub fn candidates(self) -> &'static [Self] {
        match self {
            Self::Auto => &[Self::Cuda, Self::Metal, Self::Vulkan, Self::Cpu],
            Self::Cpu => &[Self::Cpu],
            Self::Cuda => &[Self::Cuda],
            Self::Metal => &[Self::Metal],
            Self::Vulkan => &[Self::Vulkan],
        }
    }

    #[must_use]
    pub fn compiled(self) -> bool {
        match self {
            Self::Auto | Self::Cpu => true,
            Self::Cuda => cfg!(feature = "cuda"),
            Self::Metal => cfg!(feature = "metal"),
            Self::Vulkan => cfg!(feature = "vulkan"),
        }
    }
}

pub trait Backend: Send + Sync {
    fn name(&self) -> String;
    fn count_tokens(&self, text: &str) -> Result<usize>;
    fn generate(&self, voice: Voice, text: &str, stop: &AtomicBool) -> Result<Generation>;
}

struct TypedBackend<Q: BackendQ> {
    model: TtsModel<Q>,
    tokenizer: Arc<Tokenizer>,
    woman: VoiceState<Q>,
    man: VoiceState<Q>,
}

impl<Q: BackendQ> TypedBackend<Q> {
    fn new(device: Q::B, assets: &Assets) -> Result<Self> {
        let tokenizer = Arc::clone(&assets.tokenizer);
        let model = TtsModel::<Q>::load(
            &assets.weights,
            assets.config.clone(),
            Arc::clone(&tokenizer),
            device,
            assets.config.default_temperature,
            0,
        )?;
        let woman = model.voice_from_pcm(&assets.woman.0, assets.woman.1)?;
        let man = model.voice_from_pcm(&assets.man.0, assets.man.1)?;
        Ok(Self {
            model,
            tokenizer,
            woman,
            man,
        })
    }
}

impl<Q: BackendQ> Backend for TypedBackend<Q> {
    fn name(&self) -> String {
        self.model.device_name()
    }

    fn count_tokens(&self, text: &str) -> Result<usize> {
        self.tokenizer.count(text)
    }

    fn generate(&self, voice: Voice, text: &str, stop: &AtomicBool) -> Result<Generation> {
        let state = match voice {
            Voice::Woman => &self.woman,
            Voice::Man => &self.man,
        };
        self.model.generate_chunk(state, text, stop)
    }
}

/// A fallback that builds the CPU only when an automatic accelerator fails. Generation is
/// serialized by `Engine`, so the failed model can be dropped before the CPU model is allocated.
struct AutoBackend {
    accelerated: std::sync::Mutex<Option<Box<dyn Backend>>>,
    cpu: std::sync::Mutex<Option<Box<dyn Backend>>>,
    assets: Arc<Assets>,
    failed: AtomicBool,
}

impl Backend for AutoBackend {
    fn name(&self) -> String {
        if self.failed.load(Ordering::Relaxed) {
            "cpu (automatic fallback)".to_string()
        } else {
            self.accelerated
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .as_ref()
                .map_or_else(|| "cpu".to_string(), |backend| backend.name())
        }
    }

    fn count_tokens(&self, text: &str) -> Result<usize> {
        self.assets.tokenizer.count(text)
    }

    fn generate(&self, voice: Voice, text: &str, stop: &AtomicBool) -> Result<Generation> {
        if !self.failed.load(Ordering::Relaxed) {
            let accelerated = self
                .accelerated
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(accelerated) = accelerated.as_ref() {
                match accelerated.generate(voice, text, stop) {
                    Ok(generation) => return Ok(generation),
                    Err(error) if stop.load(Ordering::Relaxed) => return Err(error),
                    Err(error) => {
                        log::warn!("accelerated synthesis failed ({error:#}); falling back to CPU");
                        self.failed.store(true, Ordering::Relaxed);
                    }
                }
            }
        }
        self.accelerated
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        let mut cpu = self
            .cpu
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if cpu.is_none() {
            *cpu = Some(build(DeviceChoice::Cpu, &self.assets)?);
        }
        cpu.as_ref()
            .expect("CPU was just initialized")
            .generate(voice, text, stop)
    }
}

pub fn build(choice: DeviceChoice, assets: &Assets) -> Result<Box<dyn Backend>> {
    match choice {
        DeviceChoice::Cpu => Ok(Box::new(TypedBackend::<xn::Unquantized<f32, _>>::new(
            xn::CPU,
            assets,
        )?)),
        DeviceChoice::Cuda => build_cuda(assets),
        DeviceChoice::Metal => build_metal(assets),
        DeviceChoice::Vulkan => build_vulkan(assets),
        DeviceChoice::Auto => bail!("automatic selection is handled by build_auto"),
    }
}

pub fn build_auto(assets: &Arc<Assets>) -> Result<Box<dyn Backend>> {
    for choice in DeviceChoice::Auto.candidates() {
        if !choice.compiled() {
            continue;
        }
        match build(*choice, assets) {
            Ok(backend) => {
                log::info!("using {} backend", backend.name());
                if *choice == DeviceChoice::Cpu {
                    return Ok(backend);
                }
                return Ok(Box::new(AutoBackend {
                    accelerated: std::sync::Mutex::new(Some(backend)),
                    cpu: std::sync::Mutex::new(None),
                    assets: Arc::clone(assets),
                    failed: AtomicBool::new(false),
                }));
            }
            Err(error) => {
                log::warn!("cannot initialize {choice:?} ({error:#}); trying next backend");
            }
        }
    }
    bail!("no inference backend could be initialized")
}

#[cfg(feature = "cuda")]
fn build_cuda(assets: &Assets) -> Result<Box<dyn Backend>> {
    let device = xn::cuda_backend::Device::new(0)?;
    Ok(Box::new(TypedBackend::<xn::Unquantized<f32, _>>::new(
        device, assets,
    )?))
}

#[cfg(not(feature = "cuda"))]
fn build_cuda(_assets: &Assets) -> Result<Box<dyn Backend>> {
    bail!("CUDA is not compiled in; rebuild with --features cuda")
}

#[cfg(feature = "metal")]
fn build_metal(assets: &Assets) -> Result<Box<dyn Backend>> {
    Ok(Box::new(TypedBackend::<xn::Unquantized<f32, _>>::new(
        xn::metal_backend::Device::new(0)?,
        assets,
    )?))
}

#[cfg(not(feature = "metal"))]
fn build_metal(_assets: &Assets) -> Result<Box<dyn Backend>> {
    bail!("Metal is not compiled in; rebuild with --features metal")
}

#[cfg(feature = "vulkan")]
fn build_vulkan(assets: &Assets) -> Result<Box<dyn Backend>> {
    Ok(Box::new(TypedBackend::<xn::Unquantized<f32, _>>::new(
        xn::vulkan_backend::Device::new(0)?,
        assets,
    )?))
}

#[cfg(not(feature = "vulkan"))]
fn build_vulkan(_assets: &Assets) -> Result<Box<dyn Backend>> {
    bail!("Vulkan is not compiled in; rebuild with --features vulkan")
}

/// Cap shared by every backend, mirroring Cilla's estimate.
pub fn generation_cap_seconds(token_count: usize) -> f64 {
    let frames = ((token_count as f64 / 3.0 + 2.0) * 12.5).ceil();
    frames / 12.5
}

/// Retries a chunk and recursively halves runaway text. Each result is returned only after it is
/// known not to need replacement, so device fallback and retries never repeat published audio.
pub fn generate_recovering(
    backend: &dyn Backend,
    voice: Voice,
    text: &str,
    tokens: usize,
    stop: &AtomicBool,
    depth: usize,
) -> Result<Vec<f32>> {
    let cap = generation_cap_seconds(tokens);
    let mut shortest = None;
    for _ in 0..=1 {
        if stop.load(Ordering::Relaxed) {
            bail!("synthesis cancelled");
        }
        let generation = backend.generate(voice, text, stop)?;
        let duration = generation.audio.len() as f64 / 24_000.0;
        if !generation.hit_length_cap && duration <= f64::from(farsi::CAP_RATIO) * cap {
            return Ok(generation.audio);
        }
        if shortest
            .as_ref()
            .is_none_or(|audio: &Vec<f32>| generation.audio.len() < audio.len())
        {
            shortest = Some(generation.audio);
        }
    }
    let words: Vec<_> = text.split_whitespace().collect();
    if depth >= farsi::MAX_SPLIT_DEPTH || words.len() < 4 {
        log::warn!("chunk still hit the generation cap after splitting: {text}");
        return Ok(shortest.unwrap_or_else(|| vec![0.0]));
    }
    let half = words.len() / 2;
    log::info!("chunk hit the generation cap; splitting into two pieces");
    let mut output = Vec::new();
    for (index, piece) in [words[..half].join(" "), words[half..].join(" ")]
        .iter()
        .enumerate()
    {
        if stop.load(Ordering::Relaxed) {
            bail!("synthesis cancelled");
        }
        if index > 0 {
            output.resize(output.len() + 1_200, 0.0);
        }
        let piece_audio = generate_recovering(
            backend,
            voice,
            piece,
            backend.count_tokens(piece)?,
            stop,
            depth + 1,
        )?;
        output.extend(piece_audio);
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct FakeBackend {
        calls: Mutex<Vec<String>>,
        attempts_per_text: usize,
    }

    impl Backend for FakeBackend {
        fn name(&self) -> String {
            "fake".to_string()
        }
        fn count_tokens(&self, _text: &str) -> Result<usize> {
            Ok(1)
        }
        fn generate(&self, _voice: Voice, text: &str, _stop: &AtomicBool) -> Result<Generation> {
            self.calls.lock().unwrap().push(text.to_string());
            let attempts = self
                .calls
                .lock()
                .unwrap()
                .iter()
                .filter(|call| call.as_str() == text)
                .count();
            let done = attempts >= self.attempts_per_text;
            Ok(Generation {
                audio: vec![0.1; if done { 100 } else { 200_000 }],
                hit_length_cap: !done,
            })
        }
    }

    #[test]
    fn retry_recovers_a_runaway_chunk() {
        let backend = FakeBackend {
            calls: Mutex::new(Vec::new()),
            attempts_per_text: 2,
        };
        let audio = generate_recovering(
            &backend,
            Voice::Woman,
            "سلام به شما",
            1,
            &AtomicBool::new(false),
            0,
        )
        .unwrap();
        assert_eq!(audio.len(), 100);
        assert_eq!(backend.calls.lock().unwrap().len(), 2);
    }

    struct SplitBackend {
        calls: Mutex<Vec<String>>,
    }

    impl Backend for SplitBackend {
        fn name(&self) -> String {
            "split-mock".to_string()
        }
        fn count_tokens(&self, _text: &str) -> Result<usize> {
            Ok(1)
        }
        fn generate(&self, _voice: Voice, text: &str, _stop: &AtomicBool) -> Result<Generation> {
            self.calls.lock().unwrap().push(text.to_string());
            let runaway = text == "یک دو سه چهار پنج شش هفت هشت";
            Ok(Generation {
                audio: vec![0.1; if runaway { 200_000 } else { 100 }],
                hit_length_cap: runaway,
            })
        }
    }

    #[test]
    fn runaways_split_at_word_boundaries() {
        let backend = SplitBackend {
            calls: Mutex::new(Vec::new()),
        };
        let audio = generate_recovering(
            &backend,
            Voice::Man,
            "یک دو سه چهار پنج شش هفت هشت",
            1,
            &AtomicBool::new(false),
            0,
        )
        .unwrap();
        assert_eq!(audio.len(), 1400);
        assert_eq!(
            backend.calls.lock().unwrap().as_slice(),
            [
                "یک دو سه چهار پنج شش هفت هشت",
                "یک دو سه چهار پنج شش هفت هشت",
                "یک دو سه چهار",
                "پنج شش هفت هشت"
            ]
        );
    }

    #[test]
    fn cancellation_does_not_start_another_attempt() {
        let backend = FakeBackend {
            calls: Mutex::new(Vec::new()),
            attempts_per_text: 2,
        };
        let error =
            generate_recovering(&backend, Voice::Woman, "سلام", 1, &AtomicBool::new(true), 0)
                .unwrap_err();
        assert!(error.to_string().contains("cancelled"));
        assert!(backend.calls.lock().unwrap().is_empty());
    }

    #[test]
    fn only_auto_selects_multiple_devices() {
        assert_eq!(
            DeviceChoice::Auto.candidates().last(),
            Some(&DeviceChoice::Cpu)
        );
        assert_eq!(DeviceChoice::Cpu.candidates(), &[DeviceChoice::Cpu]);
        assert!(DeviceChoice::Cpu.compiled());
    }
}
