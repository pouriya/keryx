//! Stateful mono PCM streaming boundary for file-independent capture and future call transports.

use anyhow::{Result, bail};

use crate::audio::ResampleStream;
use crate::vad::{Chunk, VadConfig};

/// A push-based PCM stream. Audio is converted to the model's 16 kHz mono timeline.
///
/// Keryx/Opus decoding and transport timestamps deliberately belong to the embedding application.
/// The consumer owns completed chunks until it asks the engine to recognize them.
pub struct AudioStream {
    resampler: ResampleStream,
    resampled: Vec<f32>,
    base_samples: u64,
    total_samples: u64,
    vad: VadConfig,
    finished: bool,
}

impl AudioStream {
    /// Creates an empty stream with the source sample rate.
    ///
    /// # Errors
    /// Returns an error for a zero sample rate or invalid VAD configuration.
    pub fn new(input_rate: u32, vad: VadConfig) -> Result<Self> {
        Ok(Self {
            resampler: ResampleStream::new(input_rate)?,
            resampled: Vec::new(),
            base_samples: 0,
            total_samples: 0,
            vad: vad.validate()?,
            finished: false,
        })
    }

    /// Adds arbitrary-length mono F32 frames. Call `ready_chunks` to retrieve completed speech.
    ///
    /// # Errors
    /// Returns an error for non-finite samples, resampling failures or use after `finish`.
    pub fn push(&mut self, samples: &[f32]) -> Result<()> {
        if self.finished {
            bail!("cannot push audio after finishing the stream");
        }
        let converted = self.resampler.push(samples)?;
        self.total_samples = self.total_samples.saturating_add(samples.len() as u64);
        self.resampled.extend_from_slice(&converted);
        Ok(())
    }

    /// Marks the input complete. Any sufficiently long final speech becomes ready.
    ///
    /// # Errors
    /// Returns an error if draining the resampler fails.
    pub fn finish(&mut self) -> Result<()> {
        if !self.finished {
            self.finished = true;
            let converted = self.resampler.finish()?;
            self.resampled.extend_from_slice(&converted);
        }
        Ok(())
    }

    /// Removes and returns speech chunks completed by a pause, chunk cap, or end of input.
    /// Returned timestamps remain on the stream's original 16 kHz timeline.
    pub fn ready_chunks(&mut self) -> Vec<Chunk> {
        let (found, mut keep_from) =
            crate::vad::chunks_with_trailing(&self.resampled, self.vad, self.finished);
        let window = crate::vad::window_samples(self.vad);
        let mut result = Vec::new();
        for mut chunk in found {
            if !chunk.complete {
                continue;
            }
            if self.finished {
                keep_from = chunk.end;
            } else {
                // Keep one analysis window before the next start so split overlap and left
                // padding survive arbitrary streaming frame boundaries.
                keep_from = keep_from.max(chunk.end.saturating_sub(window));
            }
            chunk.start = Self::absolute_sample(self.base_samples, chunk.start);
            chunk.end = Self::absolute_sample(self.base_samples, chunk.end);
            result.push(chunk);
        }
        // Retain VAD window boundaries across arbitrary read sizes.
        keep_from = keep_from / window * window;
        if keep_from > 0 {
            self.resampled.drain(..keep_from);
            self.base_samples = self.base_samples.saturating_add(keep_from as u64);
        }
        result
    }

    fn absolute_sample(base: u64, local: usize) -> usize {
        usize::try_from(base.saturating_add(local as u64)).unwrap_or(usize::MAX)
    }

    /// Source samples accepted so far, before resampling.
    #[must_use]
    pub fn input_samples(&self) -> u64 {
        self.total_samples
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SAMPLE_RATE;

    #[test]
    fn idle_stream_keeps_its_padding_without_accumulating_silence() {
        let mut stream = AudioStream::new(SAMPLE_RATE, VadConfig::default()).unwrap();
        let silence = [0.0; 1_537];
        for _ in 0..100 {
            stream.push(&silence).unwrap();
            assert!(stream.ready_chunks().is_empty());
            assert!(stream.resampled.len() < 3_520);
        }
        let mut utterance = vec![0.05; 8_000];
        utterance.resize(24_000, 0.0);
        stream.push(&utterance).unwrap();
        let mut recording = vec![0.0; silence.len() * 100];
        recording.extend(utterance);
        assert_eq!(
            stream.ready_chunks(),
            crate::vad::chunks(&recording, stream.vad)
        );
    }

    #[test]
    fn stream_emits_completed_utterance_once() {
        let mut stream = AudioStream::new(SAMPLE_RATE, VadConfig::default()).unwrap();
        let mut audio = vec![0.05; 8_000];
        audio.extend(vec![0.0; 16_000]);
        stream.push(&audio).unwrap();
        let first = stream.ready_chunks();
        assert_eq!(first.len(), 1);
        assert!(stream.ready_chunks().is_empty());
        assert_eq!(stream.input_samples(), 24_000);
    }

    #[test]
    fn finish_emits_short_trailing_chunk() {
        let mut stream = AudioStream::new(SAMPLE_RATE, VadConfig::default()).unwrap();
        stream.push(&vec![0.05; 8_000]).unwrap();
        assert!(stream.ready_chunks().is_empty());
        stream.finish().unwrap();
        assert_eq!(stream.ready_chunks().len(), 1);
        assert!(stream.push(&[0.0]).is_err());
    }

    #[test]
    fn stream_matches_file_audio_across_odd_frames() {
        let samples: Vec<f32> = (0..48_000_u16)
            .map(|i| (f32::from(i) * 0.07).sin())
            .collect();
        let expected = crate::Audio::from_mono(&samples, 48_000).unwrap().samples;
        let mut stream = AudioStream::new(
            48_000,
            VadConfig {
                threshold: 0.0,
                silence_ms: 50,
                padding_ms: 0,
                ..VadConfig::default()
            },
        )
        .unwrap();
        for frame in samples.chunks(137) {
            stream.push(frame).unwrap();
        }
        stream.finish().unwrap();
        let actual = stream.ready_chunks();
        assert_eq!(actual.len(), 1);
        assert_eq!(actual[0].samples, expected);
    }

    #[test]
    fn arbitrary_48k_frames_match_file_chunks_and_timestamps() {
        let mut samples = vec![0.0; 144_000];
        samples[12_000..24_000].fill(0.05);
        samples[96_000..120_000].fill(0.05);
        let expected = crate::vad::chunks(
            &crate::Audio::from_mono(&samples, 48_000).unwrap().samples,
            VadConfig::default(),
        );
        let mut stream = AudioStream::new(48_000, VadConfig::default()).unwrap();
        let mut actual = Vec::new();
        for frame in samples.chunks(960) {
            stream.push(frame).unwrap();
            actual.extend(stream.ready_chunks());
        }
        stream.finish().unwrap();
        actual.extend(stream.ready_chunks());
        assert_eq!(actual, expected);
    }

    #[test]
    fn rejects_invalid_input() {
        assert!(AudioStream::new(0, VadConfig::default()).is_err());
        let mut stream = AudioStream::new(SAMPLE_RATE, VadConfig::default()).unwrap();
        assert!(stream.push(&[f32::INFINITY]).is_err());
    }
}
