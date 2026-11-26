//! Small, dependency-free energy VAD and pause-aware chunking.

use crate::SAMPLE_RATE;
use serde::{Deserialize, Serialize};

/// Energy-based speech chunking parameters. Times are milliseconds, thresholds are RMS amplitude.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(default)]
pub struct VadConfig {
    /// RMS threshold in linear amplitude; 0.015 is approximately -36.5 dBFS.
    pub threshold: f32,
    /// Sliding analysis window.
    pub window_ms: u32,
    /// A detected utterance must contain at least this much speech.
    pub min_speech_ms: u32,
    /// End a speech chunk after this much consecutive non-speech.
    pub silence_ms: u32,
    /// Audio retained before and after detected speech.
    pub padding_ms: u32,
    /// Maximum audio duration passed to the recognizer at once.
    pub max_chunk_ms: u32,
}

impl Default for VadConfig {
    fn default() -> Self {
        Self {
            threshold: 0.015,
            window_ms: 20,
            min_speech_ms: 200,
            silence_ms: 450,
            padding_ms: 200,
            max_chunk_ms: 20_000,
        }
    }
}

impl VadConfig {
    pub(crate) fn validate(self) -> anyhow::Result<Self> {
        anyhow::ensure!(
            self.threshold.is_finite() && self.threshold >= 0.0,
            "VAD threshold must be finite and non-negative"
        );
        anyhow::ensure!(self.window_ms > 0, "VAD window must be positive");
        anyhow::ensure!(
            self.max_chunk_ms >= 1_000 && self.max_chunk_ms <= 30_000,
            "maximum chunk must be 1000–30000 ms"
        );
        Ok(self)
    }
}

/// A detected audio chunk. Timestamps refer to the original 16 kHz timeline.
#[derive(Debug, Clone, PartialEq)]
pub struct Chunk {
    /// Inclusive start in 16 kHz samples.
    pub start: usize,
    /// Exclusive end in 16 kHz samples.
    pub end: usize,
    /// Owned audio including configured padding.
    pub samples: Vec<f32>,
    /// True after a pause, at the chunk cap, or at end of input; false for trailing live audio.
    pub complete: bool,
}

/// Removes non-speech regions and cuts long speech near pauses.
#[must_use]
pub fn chunks(samples: &[f32], config: VadConfig) -> Vec<Chunk> {
    chunks_with_trailing(samples, config, true).0
}

#[allow(clippy::cast_precision_loss)] // VAD uses short analysis windows.
pub(crate) fn chunks_with_trailing(
    samples: &[f32],
    config: VadConfig,
    trailing_complete: bool,
) -> (Vec<Chunk>, usize) {
    let window = window_samples(config);
    // A live read can end in the middle of a VAD window. Evaluate that window only
    // when its remaining samples arrive, or when the stream finishes.
    let samples = if trailing_complete {
        samples
    } else {
        &samples[..samples.len() / window * window]
    };
    let speech_threshold = config.threshold * config.threshold;
    let voiced: Vec<bool> = samples
        .chunks(window)
        .map(|window| {
            window.iter().map(|sample| sample * sample).sum::<f32>()
                >= speech_threshold * window.len() as f32
        })
        .collect();
    let min_speech = (config.min_speech_ms as usize * SAMPLE_RATE as usize / 1_000).max(window);
    let silence = (config.silence_ms as usize * SAMPLE_RATE as usize / 1_000).max(window);
    let padding = config.padding_ms as usize * SAMPLE_RATE as usize / 1_000;
    let max_chunk = config.max_chunk_ms as usize * SAMPLE_RATE as usize / 1_000;
    let mut regions = Vec::new();
    let mut region_start = None;
    let mut last_voiced = 0;
    for (index, is_voiced) in voiced.iter().copied().enumerate() {
        let start = index * window;
        if is_voiced {
            region_start.get_or_insert(start);
            last_voiced = (start + window).min(samples.len());
        } else if let Some(start) = region_start {
            let region_end = (index * window).min(samples.len());
            if region_end.saturating_sub(last_voiced) >= silence {
                push_region(
                    &mut regions,
                    start,
                    last_voiced,
                    true,
                    min_speech,
                    padding,
                    samples.len(),
                );
                region_start = None;
            }
        }
    }
    if let Some(start) = region_start {
        push_region(
            &mut regions,
            start,
            last_voiced,
            trailing_complete,
            min_speech,
            padding,
            samples.len(),
        );
    }
    // Keep the leading padding for an active utterance or for the next utterance
    // if the stream is idle, so an open microphone does not accumulate silence.
    let keep_from = region_start
        .unwrap_or(samples.len())
        .saturating_sub(padding);
    (
        split_long_regions(regions, &voiced, window, max_chunk, samples),
        keep_from,
    )
}

pub(crate) fn window_samples(config: VadConfig) -> usize {
    (config.window_ms as usize * SAMPLE_RATE as usize / 1_000).max(1)
}

fn push_region(
    output: &mut Vec<(usize, usize, bool)>,
    start: usize,
    end: usize,
    complete: bool,
    min_speech: usize,
    padding: usize,
    total: usize,
) {
    if end.saturating_sub(start) >= min_speech && end > start {
        output.push((
            start.saturating_sub(padding),
            (end + padding).min(total),
            complete,
        ));
    }
}

fn split_long_regions(
    regions: Vec<(usize, usize, bool)>,
    voiced: &[bool],
    window: usize,
    max_chunk: usize,
    samples: &[f32],
) -> Vec<Chunk> {
    let mut chunks = Vec::new();
    for (start, end, complete) in regions {
        let mut chunk_start = start;
        while end - chunk_start > max_chunk {
            let search_start = chunk_start + max_chunk * 3 / 4;
            let search_end = (chunk_start + max_chunk).saturating_sub(window / 2);
            let split = quietest_point(voiced, window, search_start, search_end)
                .unwrap_or(chunk_start + max_chunk);
            chunks.push(make_chunk(chunk_start, split, true, samples));
            // A small overlap reduces word loss when no suitable pause exists.
            chunk_start = split.saturating_sub(window).max(chunk_start + 1);
        }
        if end > chunk_start {
            chunks.push(make_chunk(chunk_start, end, complete, samples));
        }
    }
    chunks
}

fn quietest_point(voiced: &[bool], window: usize, start: usize, end: usize) -> Option<usize> {
    let first = start / window;
    let last = (end / window).min(voiced.len().saturating_sub(1));
    (first..=last)
        .filter(|index| !voiced[*index])
        .map(|index| index * window + window / 2)
        .min_by_key(|point| point.abs_diff(end))
}

fn make_chunk(start: usize, end: usize, complete: bool, samples: &[f32]) -> Chunk {
    Chunk {
        start,
        end,
        samples: samples[start..end].to_vec(),
        complete,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_produces_no_chunks() {
        assert!(chunks(&vec![0.0; SAMPLE_RATE as usize * 2], VadConfig::default()).is_empty());
    }

    #[test]
    fn short_noise_is_ignored() {
        let mut audio = vec![0.0; SAMPLE_RATE as usize];
        audio[100..180].fill(0.1);
        assert!(chunks(&audio, VadConfig::default()).is_empty());
    }

    #[test]
    fn two_utterances_are_separated_and_padded() {
        let mut audio = vec![0.0; SAMPLE_RATE as usize * 3];
        audio[4_000..12_000].fill(0.05);
        audio[32_000..40_000].fill(0.05);
        let found = chunks(&audio, VadConfig::default());
        assert_eq!(found.len(), 2);
        // VAD decisions use complete 20 ms windows; the window at 3,840 samples is voiced.
        assert_eq!(found[0].start, 640);
        assert_eq!(found[0].end, 15_360);
        assert_eq!(found[1].start, 28_800);
        assert_eq!(found[1].end, 43_200);
        assert!(found.iter().all(|chunk| chunk.complete));
    }

    #[test]
    fn sustained_speech_is_capped() {
        let audio = vec![0.05; SAMPLE_RATE as usize * 55];
        let config = VadConfig {
            silence_ms: 2_000,
            ..VadConfig::default()
        };
        let found = chunks(&audio, config);
        assert!(found.len() >= 3);
        assert!(
            found
                .iter()
                .all(|chunk| chunk.samples.len() <= 20 * SAMPLE_RATE as usize)
        );
        assert!(found.windows(2).all(|pair| pair[0].end >= pair[1].start));
    }

    #[test]
    fn long_speech_prefers_a_pause() {
        let mut audio = vec![0.05; SAMPLE_RATE as usize * 30];
        audio[18 * SAMPLE_RATE as usize..18 * SAMPLE_RATE as usize + 800].fill(0.0);
        let found = chunks(&audio, VadConfig::default());
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].start, 0);
        assert_eq!(found[0].end, 288_480); // Center of the last quiet window.
        assert!(found.iter().all(|chunk| chunk.samples.len() <= 320_000));
    }

    #[test]
    fn config_rejects_invalid_values() {
        assert!(
            VadConfig {
                max_chunk_ms: 31_000,
                ..VadConfig::default()
            }
            .validate()
            .is_err()
        );
        assert!(
            VadConfig {
                threshold: f32::NAN,
                ..VadConfig::default()
            }
            .validate()
            .is_err()
        );
    }
}
