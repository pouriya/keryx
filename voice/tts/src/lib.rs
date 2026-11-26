//! Fully offline Farsi text-to-speech using a local Cilla Lite model directory.
//!
//! The synchronous streaming API yields owned mono F32 PCM chunks at 24 kHz. Chunks are sentence
//! sized because Cilla's runaway recovery may replace a chunk before it is safe to publish it.

mod assets;
mod audio;
mod backend;
mod config;
mod farsi;
mod model;
mod rng;
mod tokenizer;
mod weights;

pub use assets::{MODEL_FILES, Voice};
pub use audio::{write_pcm16, write_wav, write_wav_to};
pub use backend::DeviceChoice;

use anyhow::{Result, bail};
use assets::Assets;
use backend::Backend;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub const SAMPLE_RATE: u32 = keryx_voice_audio::TTS_RATE;

/// Normalizes text without loading the inference model. Useful for inspecting CLI input.
///
/// # Errors
/// Returns an error when normalization leaves no Persian letters to speak.
pub fn normalization_for_cli(text: &str) -> Result<String> {
    let normalized = farsi::normalize(&farsi::with_end(text));
    if normalized.trim().is_empty() {
        bail!("nothing to say: the text has no Persian letters; write it in Persian letters");
    }
    Ok(normalized)
}

/// Plans an already-normalized string with any `SentencePiece`-compatible token counter.
///
/// # Errors
/// Returns an error if the supplied token counter rejects any candidate piece.
pub fn plan_with<E>(
    normalized: &str,
    mut count: impl FnMut(&str) -> std::result::Result<usize, E>,
) -> Result<Vec<String>>
where
    E: Into<anyhow::Error>,
{
    let mut tokenize_error = None;
    let pieces = farsi::split_sentences(
        normalized,
        |piece| match count(piece) {
            Ok(tokens) => tokens,
            Err(cause) => {
                tokenize_error = Some(cause);
                usize::MAX
            }
        },
        80,
        8,
    );
    if let Some(error) = tokenize_error {
        return Err(error.into().context("cannot tokenize input"));
    }
    Ok(pieces)
}

/// A loaded engine. Generation is serialized internally because transformer prefixes are copied
/// into per-request buffers and the model's noise generator is stateful.
pub struct Engine {
    backend: Box<dyn Backend>,
    tokenizer: Arc<tokenizer::Tokenizer>,
    generation_lock: std::sync::Mutex<()>,
}

impl Engine {
    /// Loads the model and voice prompts from a local directory.
    ///
    /// `Auto` tries compiled-in CUDA, Metal and Vulkan backends, then CPU. An explicitly requested
    /// unavailable accelerator is an error; CPU itself is always available.
    ///
    /// # Errors
    /// Returns an error if local assets are invalid or the selected backend cannot initialize.
    pub fn load(directory: &Path, device: DeviceChoice) -> Result<Self> {
        let assets = Arc::new(Assets::load(directory)?);
        let backend = if device == DeviceChoice::Auto {
            backend::build_auto(&assets)?
        } else {
            backend::build(device, &assets)?
        };
        let tokenizer = Arc::clone(&assets.tokenizer);
        Ok(Self {
            backend,
            tokenizer,
            generation_lock: std::sync::Mutex::new(()),
        })
    }

    pub fn sample_rate(&self) -> u32 {
        SAMPLE_RATE
    }

    pub fn device_name(&self) -> String {
        self.backend.name()
    }

    /// Normalizes Farsi text, splits it at sentence boundaries and calls `on_chunk` for each
    /// recovered, trimmed piece and its following pause. Stop is cooperative between model frames.
    ///
    /// # Errors
    ///
    /// Returns an error for empty/non-Farsi input, tokenizer or inference failures, cancellation,
    /// or an error returned by `on_chunk`.
    pub fn speak_stream<F>(
        &self,
        voice: Voice,
        text: &str,
        stop: &AtomicBool,
        mut on_chunk: F,
    ) -> Result<()>
    where
        F: FnMut(&[f32]) -> Result<()>,
    {
        if text.trim().is_empty() {
            bail!("nothing to say: input text is empty");
        }
        let normalized = normalization_for_cli(text)?;
        let pieces = plan_with(&normalized, |piece| self.tokenizer.count(piece))?;
        if pieces.is_empty() {
            bail!("nothing to say after Farsi normalization");
        }
        let _guard = self
            .generation_lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for (index, piece) in pieces.iter().enumerate() {
            if stop.load(Ordering::Relaxed) {
                bail!("synthesis cancelled");
            }
            let tokens = self.tokenizer.count(piece)?;
            let audio =
                backend::generate_recovering(self.backend.as_ref(), voice, piece, tokens, stop, 0)?;
            if stop.load(Ordering::Relaxed) {
                bail!("synthesis cancelled");
            }
            let audio = farsi::trim_silence(&audio, SAMPLE_RATE as usize, 120.0);
            on_chunk(&audio)?;
            if stop.load(Ordering::Relaxed) {
                bail!("synthesis cancelled");
            }
            if index + 1 < pieces.len() {
                let pause = vec![0.0; farsi::PAUSE_SAMPLES];
                on_chunk(&pause)?;
            }
        }
        Ok(())
    }

    /// Convenience wrapper that collects the same stream into one PCM buffer.
    ///
    /// # Errors
    /// Returns the same normalization, cancellation, tokenizer and inference errors as
    /// [`Self::speak_stream`].
    pub fn speak(&self, voice: Voice, text: &str) -> Result<Vec<f32>> {
        let mut pcm = Vec::new();
        self.speak_stream(voice, text, &AtomicBool::new(false), |chunk| {
            pcm.extend_from_slice(chunk);
            Ok(())
        })?;
        Ok(pcm)
    }

    /// Returns the exact normalized text and sentence pieces used for synthesis.
    ///
    /// # Errors
    /// Returns an error if the tokenizer rejects the normalized text.
    pub fn plan(&self, text: &str) -> Result<Vec<String>> {
        let normalized = farsi::normalize(&farsi::with_end(text));
        if normalized.is_empty() {
            return Ok(Vec::new());
        }
        plan_with(&normalized, |piece| self.tokenizer.count(piece))
    }
}
