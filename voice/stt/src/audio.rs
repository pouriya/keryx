// Downmixing and resampling intentionally reduce samples to the model's F32 format.
#![allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]

use anyhow::{Context, Result, bail};
use rubato::{FftFixedIn, Resampler};
use std::io::{Read, Seek};
use std::path::Path;

use crate::SAMPLE_RATE;

const RESAMPLE_BLOCK: usize = 1024;

/// Mono floating-point PCM at the model's required sample rate.
#[derive(Debug, Clone, PartialEq)]
pub struct Audio {
    /// Samples nominally in `-1.0..=1.0`.
    pub samples: Vec<f32>,
}

impl Audio {
    /// Reads a RIFF WAV or raw signed 16-bit little-endian PCM file.
    ///
    /// # Errors
    /// Returns an error for unsupported encodings, invalid sample rates or I/O failures.
    pub fn read(path: &Path, pcm_rate: Option<u32>, pcm_channels: Option<u16>) -> Result<Self> {
        let extension = path.extension().and_then(|value| value.to_str());
        if extension.is_some_and(|value| value.eq_ignore_ascii_case("pcm")) {
            let bytes = std::fs::read(path)
                .with_context(|| format!("cannot read PCM input {}", path.display()))?;
            let rate = pcm_rate.context("raw PCM needs --pcm-rate (normally 24000 or 16000)")?;
            let channels = pcm_channels.unwrap_or(1);
            return decode_pcm16(&bytes, rate, channels);
        }
        let file = std::fs::File::open(path)
            .with_context(|| format!("cannot open WAV input {}", path.display()))?;
        decode_wav(file)
    }

    /// Decodes a RIFF WAV from any reader.
    ///
    /// # Errors
    /// Returns an error for unsupported encodings, invalid sample rates or I/O failures.
    pub fn from_wav_reader<R: Read + Seek>(reader: R) -> Result<Self> {
        decode_wav(reader)
    }

    /// Decodes raw signed 16-bit little-endian PCM and converts it to 16 kHz mono.
    ///
    /// # Errors
    /// Returns an error for invalid rates, channel counts, odd-sized input or empty audio.
    pub fn from_pcm16(bytes: &[u8], rate: u32, channels: u16) -> Result<Self> {
        decode_pcm16(bytes, rate, channels)
    }

    /// Resamples mono PCM while preserving finite samples.
    ///
    /// # Errors
    /// Returns an error for invalid rates, empty input or non-finite samples.
    pub fn from_mono(samples: &[f32], rate: u32) -> Result<Self> {
        if samples.is_empty() {
            bail!("audio is empty");
        }
        let mut converter = ResampleStream::new(rate)?;
        let mut samples = converter.push(samples)?;
        samples.extend(converter.finish()?);
        if samples.is_empty() {
            bail!("audio is empty after resampling");
        }
        Ok(Self { samples })
    }
}

fn decode_wav<R: Read + Seek>(reader: R) -> Result<Audio> {
    let mut wav = hound::WavReader::new(reader).context("cannot parse RIFF WAV input")?;
    let spec = wav.spec();
    if spec.channels == 0 {
        bail!("WAV has no audio channels");
    }
    if spec.sample_rate == 0 {
        bail!("WAV sample rate must be greater than zero");
    }
    let mono: Vec<f32> = match (spec.sample_format, spec.bits_per_sample) {
        (hound::SampleFormat::Int, 8 | 16 | 24 | 32) => {
            let scale = 2_f32.powi(i32::from(spec.bits_per_sample) - 1);
            let mut sums = Vec::new();
            for sample in wav.samples::<i32>() {
                let sample = sample.context("cannot decode WAV integer sample")?;
                if sums.len() % usize::from(spec.channels) == 0 {
                    sums.push(0.0_f64);
                }
                *sums.last_mut().expect("one sum was just added") += f64::from(sample);
            }
            if !wav.len().is_multiple_of(u32::from(spec.channels)) {
                bail!("WAV ends in an incomplete multichannel frame");
            }
            sums.into_iter()
                .map(|sum| (sum / f64::from(spec.channels)) as f32 / scale)
                .collect()
        }
        (hound::SampleFormat::Float, 32) => {
            let mut sums = Vec::new();
            for sample in wav.samples::<f32>() {
                let sample = sample.context("cannot decode WAV float sample")?;
                if !sample.is_finite() {
                    bail!("WAV contains NaN or infinite samples");
                }
                if sums.len() % usize::from(spec.channels) == 0 {
                    sums.push(0.0_f64);
                }
                *sums.last_mut().expect("one sum was just added") += f64::from(sample);
            }
            if !wav.len().is_multiple_of(u32::from(spec.channels)) {
                bail!("WAV ends in an incomplete multichannel frame");
            }
            sums.into_iter()
                .map(|sum| (sum / f64::from(spec.channels)) as f32)
                .collect()
        }
        _ => bail!(
            "unsupported WAV encoding: {:?}, {} bits; use PCM8/16/24/32 or F32",
            spec.sample_format,
            spec.bits_per_sample
        ),
    };
    Audio::from_mono(&mono, spec.sample_rate)
}

fn decode_pcm16(bytes: &[u8], rate: u32, channels: u16) -> Result<Audio> {
    if channels == 0 {
        bail!("PCM channel count must be greater than zero");
    }
    let frame_bytes = usize::from(channels) * 2;
    if bytes.is_empty() || !bytes.len().is_multiple_of(frame_bytes) {
        bail!("raw PCM must contain complete signed 16-bit frames");
    }
    let samples: Vec<f32> = bytes
        .chunks_exact(frame_bytes)
        .map(|frame| {
            let sum: i32 = frame
                .chunks_exact(2)
                .map(|sample| i32::from(i16::from_le_bytes([sample[0], sample[1]])))
                .sum();
            sum as f32 / (f32::from(channels) * 32768.0)
        })
        .collect();
    Audio::from_mono(&samples, rate)
}

/// Persistent band-limited mono resampler. State is retained across arbitrary input frames.
pub(crate) struct ResampleStream {
    source_rate: u32,
    inner: Option<FftFixedIn<f32>>,
    input: Vec<f32>,
    output: Vec<f32>,
    input_samples: u64,
    produced_samples: usize,
    emitted_samples: usize,
    delay: usize,
    finished: bool,
}

impl ResampleStream {
    pub(crate) fn new(source_rate: u32) -> Result<Self> {
        if source_rate == 0 {
            bail!("sample rate must be greater than zero");
        }
        let inner = if source_rate == SAMPLE_RATE {
            None
        } else {
            let inner = FftFixedIn::<f32>::new(
                source_rate as usize,
                SAMPLE_RATE as usize,
                RESAMPLE_BLOCK,
                2,
                1,
            )
            .context("cannot initialize audio resampler")?;
            // The leading group delay is discarded in take_output(); finish() recovers the tail.
            Some(inner)
        };
        let delay = inner.as_ref().map_or(0, Resampler::output_delay);
        Ok(Self {
            source_rate,
            inner,
            input: Vec::new(),
            output: Vec::new(),
            input_samples: 0,
            produced_samples: 0,
            emitted_samples: 0,
            delay,
            finished: false,
        })
    }

    pub(crate) fn push(&mut self, samples: &[f32]) -> Result<Vec<f32>> {
        if self.finished {
            bail!("cannot push audio after finishing resampling");
        }
        if samples.iter().any(|sample| !sample.is_finite()) {
            bail!("audio contains NaN or infinite samples");
        }
        self.input_samples = self.input_samples.saturating_add(samples.len() as u64);
        if self.source_rate == SAMPLE_RATE {
            self.produced_samples += samples.len();
            self.emitted_samples += samples.len();
            return Ok(samples.to_vec());
        }
        self.input.extend_from_slice(samples);
        let complete = self.input.len() / RESAMPLE_BLOCK * RESAMPLE_BLOCK;
        if complete == 0 {
            return Ok(Vec::new());
        }
        let rest = self.input.split_off(complete);
        let input = std::mem::replace(&mut self.input, rest);
        let inner = self
            .inner
            .as_mut()
            .expect("resampler exists for different rate");
        for frame in input.chunks_exact(RESAMPLE_BLOCK) {
            let output = inner
                .process(&[frame], None)
                .context("cannot resample audio")?;
            self.produced_samples += output[0].len();
            self.output.extend_from_slice(&output[0]);
        }
        Ok(self.take_output(false))
    }

    pub(crate) fn finish(&mut self) -> Result<Vec<f32>> {
        if self.finished {
            return Ok(Vec::new());
        }
        self.finished = true;
        if self.source_rate == SAMPLE_RATE {
            return Ok(Vec::new());
        }
        // Zero-pad just far enough to recover both buffered source samples and filter delay.
        // Extra padded output is truncated to the source duration below.
        let expected = self.expected_output_samples();
        let input = std::mem::take(&mut self.input);
        let inner = self
            .inner
            .as_mut()
            .expect("resampler exists for different rate");
        let output = inner
            .process_partial(Some(&[input]), None)
            .context("cannot finish resampling")?;
        self.produced_samples += output[0].len();
        self.output.extend_from_slice(&output[0]);
        while self.produced_samples.saturating_sub(self.delay) < expected {
            let output = inner
                .process_partial::<Vec<f32>>(None, None)
                .context("cannot drain resampler")?;
            // FftFixedIn may need more than one zero block before its next output block.
            self.produced_samples += output[0].len();
            self.output.extend_from_slice(&output[0]);
        }
        Ok(self.take_output(true))
    }

    fn expected_output_samples(&self) -> usize {
        (u128::from(self.input_samples) * u128::from(SAMPLE_RATE))
            .div_ceil(u128::from(self.source_rate)) as usize
    }

    fn take_output(&mut self, finish: bool) -> Vec<f32> {
        let skip = self.delay.min(self.produced_samples) - self.emitted_samples.min(self.delay);
        let skip = skip.min(self.output.len());
        self.output.drain(..skip);
        if finish {
            let remaining = self
                .expected_output_samples()
                .saturating_sub(self.emitted_samples);
            self.output.truncate(remaining);
        }
        self.emitted_samples += self.output.len();
        std::mem::take(&mut self.output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn wav_bytes(spec: hound::WavSpec, samples: &[i32]) -> Vec<u8> {
        let mut bytes = Cursor::new(Vec::new());
        let mut writer = hound::WavWriter::new(&mut bytes, spec).unwrap();
        for &sample in samples {
            writer.write_sample(sample).unwrap();
        }
        writer.finalize().unwrap();
        bytes.into_inner()
    }

    #[test]
    fn stereo_pcm_is_averaged_and_resampled() {
        let rate = 48_000;
        let samples: Vec<i16> = (0..rate / 10)
            .flat_map(|index| {
                let sample = ((index as f32 * 0.1).sin() * 8_000.0) as i16;
                [sample, -sample / 2]
            })
            .collect();
        let bytes: Vec<u8> = samples
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect();
        let audio = Audio::from_pcm16(&bytes, rate, 2).unwrap();
        assert!((audio.samples.len() as f64 / 16_000.0 - 0.1).abs() < 0.003);
        assert!(audio.samples.iter().all(|sample| sample.is_finite()));
    }

    #[test]
    fn wav_integer_formats_are_supported() {
        for bits in [8, 16, 24, 32] {
            let spec = hound::WavSpec {
                channels: 1,
                sample_rate: SAMPLE_RATE,
                bits_per_sample: bits,
                sample_format: hound::SampleFormat::Int,
            };
            let audio = Audio::from_wav_reader(Cursor::new(wav_bytes(spec, &[100; 32]))).unwrap();
            assert_eq!(audio.samples.len(), 32);
        }
    }

    #[test]
    fn wav_float_and_raw_round_trip() {
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: SAMPLE_RATE,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        let mut bytes = Cursor::new(Vec::new());
        let mut writer = hound::WavWriter::new(&mut bytes, spec).unwrap();
        for sample in [0.0, 0.5, -0.5] {
            writer.write_sample(sample).unwrap();
        }
        writer.finalize().unwrap();
        let audio = Audio::from_wav_reader(Cursor::new(bytes.into_inner())).unwrap();
        assert_eq!(audio.samples, [0.0, 0.5, -0.5]);

        let raw = Audio::from_pcm16(&[0, 0, 0, 64, 0, 192], SAMPLE_RATE, 1).unwrap();
        assert_eq!(raw.samples, [0.0, 0.5, -0.5]);
    }

    #[test]
    fn bad_audio_is_rejected() {
        assert!(Audio::from_pcm16(&[1], SAMPLE_RATE, 1).is_err());
        assert!(Audio::from_pcm16(&[0, 0], 0, 1).is_err());
        assert!(Audio::from_mono(&[f32::NAN], SAMPLE_RATE).is_err());
    }

    #[test]
    fn resampling_sine_preserves_frequency() {
        let source_rate = 24_000;
        let samples: Vec<f32> = (0..source_rate)
            .map(|i| (2.0 * std::f32::consts::PI * 440.0 * i as f32 / source_rate as f32).sin())
            .collect();
        let audio = Audio::from_mono(&samples, source_rate).unwrap();
        assert_eq!(audio.samples.len(), 16_000);
        let crossings = audio
            .samples
            .windows(2)
            .filter(|pair| pair[0] < 0.0 && pair[1] >= 0.0)
            .count();
        assert!(
            (438..=442).contains(&crossings),
            "samples={}, crossings={crossings}",
            audio.samples.len()
        );
        assert!(audio.samples.iter().all(|sample| sample.abs() <= 1.01));
    }

    #[test]
    fn resampling_preserves_short_and_partial_durations() {
        for (rate, count) in [
            (48_000, 960),
            (24_000, 1),
            (48_000, 4_801),
            (44_100, 44_100),
        ] {
            let samples = vec![0.0; count];
            let audio = Audio::from_mono(&samples, rate).unwrap();
            let expected = (count * SAMPLE_RATE as usize).div_ceil(rate as usize);
            assert_eq!(audio.samples.len(), expected, "rate={rate}, input={count}");
            assert!(audio.samples.iter().all(|sample| *sample == 0.0));
        }
    }

    #[test]
    fn split_resampling_matches_one_shot() {
        let samples: Vec<f32> = (0..48_000).map(|i| (i as f32 * 0.07).sin()).collect();
        let expected = Audio::from_mono(&samples, 48_000).unwrap().samples;
        let mut converter = ResampleStream::new(48_000).unwrap();
        let mut actual = Vec::new();
        for frame in samples.chunks(137) {
            actual.extend(converter.push(frame).unwrap());
        }
        actual.extend(converter.finish().unwrap());
        assert_eq!(actual, expected);
    }
}
