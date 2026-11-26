//! Fully offline Farsi/English speech-to-text using a local Taraneh-WBase GGML file.
//!
//! The GGML file includes the weights, tokenizer and mel filters. Live transport is separate: feed
//! mono PCM into [`AudioStream`] and pass completed chunks to [`Engine::transcribe_stream`].

#![allow(unsafe_code)]

mod audio;
mod model;
/// TXT, JSON and SRT serialization for recognition results.
pub mod output;
mod stream;
pub mod vad;

pub use audio::Audio;
pub use model::DeviceChoice;
pub use stream::AudioStream;
pub use vad::VadConfig;

use anyhow::Result;
use clap::ValueEnum;
use model::Recognizer;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Input rate required by Taraneh/Whisper after internal conversion.
pub const SAMPLE_RATE: u32 = keryx_voice_audio::STT_RATE;

/// Spoken language selected for decoding. Automatic language detection is intentionally excluded:
/// Taraneh is Persian-fine-tuned and bilingual/mixed-language behavior must be explicit and tested.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    /// Persian/Farsi (`fa`), the checkpoint's fine-tuning language.
    #[default]
    #[value(alias = "fa")]
    Farsi,
    /// English (`en`), inherited from multilingual Whisper Base.
    #[value(alias = "en")]
    English,
}

impl Language {
    /// ISO 639-1 code passed to whisper.cpp.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Farsi => "fa",
            Self::English => "en",
        }
    }
}

/// One recognized utterance. Boundaries come from VAD, not model-generated timestamp tokens.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Segment {
    /// Inclusive start on the original input's microsecond timeline.
    pub start_us: u64,
    /// Exclusive end on the original input's microsecond timeline.
    pub end_us: u64,
    /// Recognized UTF-8 text with whitespace collapsed.
    pub text: String,
    /// Language selected for this segment.
    pub language: Language,
}

/// Complete recognition result, suitable for TXT, JSON or SRT formatting.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Transcript {
    /// Segment texts joined by newlines.
    pub text: String,
    /// Explicit language selected for recognition.
    pub language: Language,
    /// Original audio duration in microseconds.
    pub duration_us: u64,
    /// Ordered non-empty utterances.
    pub segments: Vec<Segment>,
}

/// Recognition controls independent of the input container.
#[derive(Debug, Clone, Copy)]
pub struct TranscribeOptions {
    /// Spoken language, Farsi by default.
    pub language: Language,
    /// CPU worker threads used by whisper.cpp; defaults to one.
    pub threads: usize,
    /// Voice activity and maximum chunk settings.
    pub vad: VadConfig,
}

impl Default for TranscribeOptions {
    fn default() -> Self {
        Self {
            language: Language::Farsi,
            threads: 1,
            vad: VadConfig::default(),
        }
    }
}

/// Loaded local recognizer. Independent decoder states are created per request.
pub struct Engine {
    recognizer: Arc<Recognizer>,
}

impl Engine {
    /// Loads a local Whisper GGML checkpoint.
    ///
    /// `Auto` tries compiled-in accelerators and falls back to CPU if initialization fails.
    /// Explicit unavailable accelerators are errors.
    ///
    /// # Errors
    /// Returns an error when model initialization or the selected backend fails.
    pub fn load(model: &Path, device: DeviceChoice) -> Result<Self> {
        Ok(Self {
            recognizer: Arc::new(Recognizer::load(model, device)?),
        })
    }

    /// Actual selected device category.
    #[must_use]
    pub fn device_name(&self) -> &str {
        self.recognizer.device_name()
    }

    /// Transcribes 16 kHz mono PCM after VAD chunking. Stop is checked between utterances.
    ///
    /// # Errors
    /// Returns an error for invalid options, cancellation or inference failure.
    pub fn transcribe_pcm(
        &self,
        audio: &[f32],
        options: TranscribeOptions,
        stop: &AtomicBool,
    ) -> Result<Transcript> {
        let options = OptionsGuard::new(options)?;
        let chunks = vad::chunks(audio, options.0.vad);
        let mut segments = Vec::new();
        for chunk in &chunks {
            if stop.load(Ordering::Relaxed) {
                anyhow::bail!("transcription cancelled");
            }
            segments.extend(self.recognizer.transcribe_chunk(
                chunk,
                options.0.language,
                options.0.threads,
            )?);
        }
        Ok(make_transcript(
            segments,
            options.0.language,
            samples_to_us(audio.len()),
        ))
    }

    /// Transcribes a streaming PCM session until it is finished. Already emitted chunks are not
    /// repeated. Call this after each `push` for completed utterances, then once after `finish`.
    ///
    /// # Errors
    /// Returns an error for invalid options, cancellation or inference failure.
    pub fn transcribe_stream<F>(
        &self,
        stream: &mut AudioStream,
        language: Language,
        threads: usize,
        stop: &AtomicBool,
        mut on_segment: F,
    ) -> Result<()>
    where
        F: FnMut(Segment) -> Result<()>,
    {
        anyhow::ensure!(threads > 0, "thread count must be greater than zero");
        for chunk in stream.ready_chunks() {
            if stop.load(Ordering::Relaxed) {
                anyhow::bail!("transcription cancelled");
            }
            for segment in self
                .recognizer
                .transcribe_chunk(&chunk, language, threads)?
            {
                on_segment(segment)?;
            }
        }
        Ok(())
    }
}

struct OptionsGuard(TranscribeOptions);

impl OptionsGuard {
    fn new(options: TranscribeOptions) -> Result<Self> {
        options.vad.validate()?;
        anyhow::ensure!(
            options.threads > 0,
            "thread count must be greater than zero"
        );
        Ok(Self(options))
    }
}

fn make_transcript(segments: Vec<Segment>, language: Language, duration_us: u64) -> Transcript {
    Transcript {
        text: segments
            .iter()
            .map(|segment| segment.text.as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        language,
        duration_us,
        segments,
    }
}

fn samples_to_us(samples: usize) -> u64 {
    (samples as u64).saturating_mul(1_000_000) / u64::from(SAMPLE_RATE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_codes_are_explicit() {
        assert_eq!(Language::Farsi.code(), "fa");
        assert_eq!(Language::English.code(), "en");
    }

    #[test]
    fn transcript_text_is_segment_aligned() {
        let segments = vec![Segment {
            start_us: 0,
            end_us: 1,
            text: "سلام.".to_string(),
            language: Language::Farsi,
        }];
        let result = make_transcript(segments, Language::Farsi, 1_000_000);
        assert_eq!(result.text, "سلام.");
        assert_eq!(result.duration_us, 1_000_000);
    }

    #[test]
    fn invalid_threads_are_rejected_without_loading_model() {
        let options = TranscribeOptions {
            threads: 0,
            ..TranscribeOptions::default()
        };
        assert!(OptionsGuard::new(options).is_err());
    }
}
