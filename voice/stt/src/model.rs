use anyhow::{Context, Result, bail};
use clap::ValueEnum;
use std::ffi::{CStr, c_int, c_void};
use std::path::Path;
use std::sync::Mutex;
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

use crate::vad::Chunk;
use crate::{Language, Segment};

/// Explicit inference-device selection. Unavailable explicitly selected accelerators are errors.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ValueEnum)]
pub enum DeviceChoice {
    /// Try compiled-in CUDA, Metal and Vulkan support, then CPU.
    #[default]
    Auto,
    /// Always available portable CPU inference.
    Cpu,
    /// NVIDIA CUDA (requires the `cuda` Cargo feature).
    Cuda,
    /// Apple Metal (requires the `metal` Cargo feature).
    Metal,
    /// Vulkan (requires the `vulkan` Cargo feature).
    Vulkan,
}

impl DeviceChoice {
    /// Whether the corresponding accelerator was enabled when this crate was compiled.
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

/// Immutable model context shared by transcription calls. Each call has its own decoder state.
pub(crate) struct Recognizer {
    context: WhisperContext,
    device: String,
    // whisper.cpp exposes process-global logging hooks. Keep this lock to make context creation
    // and its backend selection deterministic when several engines are initialized concurrently.
    init_lock: Mutex<()>,
}

impl Recognizer {
    pub(crate) fn load(model: &Path, choice: DeviceChoice) -> Result<Self> {
        if !choice.compiled() {
            bail!(
                "{choice:?} is not compiled in; rebuild with --features {}",
                feature_name(choice)
            );
        }
        let mut last_error = None;
        for &candidate in candidates(choice)
            .iter()
            .filter(|candidate| candidate.compiled())
        {
            let mut parameters = WhisperContextParameters::default();
            parameters.use_gpu(candidate != DeviceChoice::Cpu);
            match WhisperContext::new_with_params(model, parameters) {
                Ok(context) => {
                    let device = if candidate == DeviceChoice::Cpu {
                        "cpu".to_string()
                    } else {
                        match accelerator_name(candidate) {
                            Some(name) => name,
                            None if choice == DeviceChoice::Auto => {
                                log::warn!(
                                    "{candidate:?} did not expose an accelerator; trying CPU"
                                );
                                continue;
                            }
                            None => {
                                bail!("{candidate:?} was requested but whisper.cpp selected no GPU")
                            }
                        }
                    };
                    return Ok(Self {
                        context,
                        device,
                        init_lock: Mutex::new(()),
                    });
                }
                Err(error) => {
                    if choice != DeviceChoice::Auto {
                        return Err(error)
                            .with_context(|| format!("cannot initialize {candidate:?}"));
                    }
                    last_error = Some(error);
                    log::warn!("cannot initialize {candidate:?}; trying next device");
                }
            }
        }
        if let Some(error) = last_error {
            Err(error).context("no inference device could initialize the Taraneh model")
        } else {
            bail!("no inference device is available")
        }
    }

    pub(crate) fn device_name(&self) -> &str {
        &self.device
    }

    pub(crate) fn transcribe_chunk(
        &self,
        chunk: &Chunk,
        language: Language,
        threads: usize,
    ) -> Result<Vec<Segment>> {
        // This lock also makes automatic recovery from a failed accelerator safe: no other call
        // can use the same context while it is being replaced.
        let _guard = self
            .init_lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut state = self
            .context
            .create_state()
            .context("cannot create recognizer state")?;
        let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        params.set_language(Some(language.code()));
        if language == Language::English {
            params.set_initial_prompt(
                "This is an English conversation. Transcribe the speech in English.",
            );
        }
        params.set_translate(false);
        params.set_no_context(true);
        params.set_no_timestamps(true);
        params.set_single_segment(true);
        params.set_temperature(0.0);
        params.set_temperature_inc(0.0); // Match Taraneh's deterministic no-fallback fast path.
        params.set_max_tokens(225);
        params.set_print_special(false);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_timestamps(false);
        params.set_suppress_blank(true);
        params.set_suppress_nst(false);
        params
            .set_n_threads(i32::try_from(threads.clamp(1, 256)).expect("thread count is bounded"));
        unsafe {
            params.set_logits_filter_callback(Some(taraneh_logits_filter), std::ptr::null_mut());
        }
        state
            .full(params, &chunk.samples)
            .context("speech recognition failed")?;
        let text = state
            .as_iter()
            .map(|segment| segment.to_string())
            .collect::<Vec<_>>()
            .join(" ");
        let text = clean_text(&text);
        if text.is_empty() {
            return Ok(Vec::new());
        }
        Ok(vec![Segment {
            start_us: samples_to_us(chunk.start),
            end_us: samples_to_us(chunk.end),
            text,
            language,
        }])
    }
}

fn candidates(choice: DeviceChoice) -> &'static [DeviceChoice] {
    match choice {
        DeviceChoice::Auto => &[
            DeviceChoice::Cuda,
            DeviceChoice::Metal,
            DeviceChoice::Vulkan,
            DeviceChoice::Cpu,
        ],
        DeviceChoice::Cpu => &[DeviceChoice::Cpu],
        DeviceChoice::Cuda => &[DeviceChoice::Cuda],
        DeviceChoice::Metal => &[DeviceChoice::Metal],
        DeviceChoice::Vulkan => &[DeviceChoice::Vulkan],
    }
}

fn feature_name(choice: DeviceChoice) -> &'static str {
    match choice {
        DeviceChoice::Cuda => "cuda",
        DeviceChoice::Metal => "metal",
        DeviceChoice::Vulkan => "vulkan",
        DeviceChoice::Auto | DeviceChoice::Cpu => "",
    }
}

fn accelerator_name(choice: DeviceChoice) -> Option<String> {
    // SAFETY: GGML owns all device pointers for process lifetime. We only enumerate valid indices,
    // copy name/description strings before returning, and create no backend or device ourselves.
    unsafe {
        for index in 0..whisper_rs::whisper_rs_sys::ggml_backend_dev_count() {
            let device = whisper_rs::whisper_rs_sys::ggml_backend_dev_get(index);
            if device.is_null()
                || whisper_rs::whisper_rs_sys::ggml_backend_dev_type(device)
                    == whisper_rs::whisper_rs_sys::ggml_backend_dev_type_GGML_BACKEND_DEVICE_TYPE_CPU
            {
                continue;
            }
            let name = whisper_rs::whisper_rs_sys::ggml_backend_dev_name(device);
            let description = whisper_rs::whisper_rs_sys::ggml_backend_dev_description(device);
            let name =
                (!name.is_null()).then(|| CStr::from_ptr(name).to_string_lossy().into_owned());
            let description = (!description.is_null())
                .then(|| CStr::from_ptr(description).to_string_lossy().into_owned());
            let text = match (name, description) {
                (Some(name), Some(description)) if name != description => {
                    format!("{name} ({description})")
                }
                (Some(name), _) => name,
                (None, Some(description)) => description,
                (None, None) => format!("{choice:?}").to_lowercase(),
            };
            return Some(format!("{}: {text}", format!("{choice:?}").to_lowercase()));
        }
    }
    None
}

const TARANEH_SUPPRESS_TOKENS: &[usize] = &[
    1, 2, 7, 8, 9, 10, 14, 25, 26, 27, 28, 29, 31, 58, 59, 60, 61, 62, 63, 90, 91, 92, 93, 359,
    503, 522, 542, 873, 893, 902, 918, 922, 931, 1350, 1853, 1982, 2460, 2627, 3246, 3253, 3268,
    3536, 3846, 3961, 4183, 4667, 6585, 6647, 7273, 9061, 9383, 10428, 10929, 11938, 12033, 12331,
    12562, 13793, 14157, 14635, 15265, 15618, 16553, 16604, 18362, 18956, 20075, 21675, 22520,
    26130, 26161, 26435, 28279, 29464, 31650, 32302, 32470, 36865, 42863, 47425, 49870, 50254,
    50258, 50358, 50359, 50360, 50361, 50362,
];

unsafe extern "C" fn taraneh_logits_filter(
    context: *mut whisper_rs::whisper_rs_sys::whisper_context,
    _state: *mut whisper_rs::whisper_rs_sys::whisper_state,
    _tokens: *const whisper_rs::whisper_rs_sys::whisper_token_data,
    n_tokens: c_int,
    logits: *mut f32,
    _user_data: *mut c_void,
) {
    // SAFETY: whisper.cpp supplies its live context and a writable n_vocab-sized logits array.
    unsafe {
        let n_vocab =
            usize::try_from(whisper_rs::whisper_rs_sys::whisper_n_vocab(context)).unwrap_or(0);
        for &token in TARANEH_SUPPRESS_TOKENS {
            if token < n_vocab {
                *logits.add(token) = f32::NEG_INFINITY;
            }
        }
        if n_tokens == 0 {
            for token in [220, 50257] {
                if token < n_vocab {
                    *logits.add(token) = f32::NEG_INFINITY;
                }
            }
        }
    }
}

fn samples_to_us(samples: usize) -> u64 {
    (samples as u64).saturating_mul(1_000_000) / u64::from(crate::SAMPLE_RATE)
}

fn clean_text(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normal_cpu_build_does_not_compile_accelerators() {
        assert!(DeviceChoice::Cpu.compiled());
        if !cfg!(feature = "vulkan") {
            assert!(!DeviceChoice::Vulkan.compiled());
        }
    }

    #[test]
    fn timestamps_are_rounded_down_from_sample_indices() {
        assert_eq!(samples_to_us(16_000), 1_000_000);
        assert_eq!(samples_to_us(16), 1_000);
        assert_eq!(samples_to_us(1), 62);
    }

    #[test]
    fn text_is_normalized_without_changing_unicode() {
        assert_eq!(clean_text("  سلام،   حال شما؟\n"), "سلام، حال شما؟");
        assert_eq!(clean_text(" Hello\n world "), "Hello world");
    }
}
